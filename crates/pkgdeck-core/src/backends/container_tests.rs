use super::*;
use crate::backends::Transport;
use std::sync::{Arc, Mutex};

type RecordedCall = (String, Vec<OsString>, bool);

#[derive(Clone)]
struct Fixture {
    output: Vec<u8>,
    build_cache: Option<String>,
    code: Option<i32>,
    failure: Option<ExecutionError>,
    calls: Arc<Mutex<Vec<RecordedCall>>>,
    shim: bool,
    fail_du: bool,
    cancel_du: bool,
    /// Replaces the `buildx du` answer while `build_cache` stays planned.
    du: Option<Completion>,
    write_failure: Option<ExecutionError>,
    write_code: Option<i32>,
    write_deferred: bool,
    /// Answers to reads by how their arguments start. Container,
    /// volume and size reads answer nothing unless set here.
    answers: Vec<(String, String)>,
    /// Replaces the answer to reads starting this way, failures too.
    replies: Vec<(String, Result<Completion, ExecutionError>)>,
}
impl Fixture {
    fn new(output: &str) -> Self {
        Self {
            output: output.as_bytes().into(),
            build_cache: None,
            code: Some(0),
            failure: None,
            calls: Arc::new(Mutex::new(vec![])),
            shim: false,
            fail_du: false,
            cancel_du: false,
            du: None,
            write_failure: None,
            write_code: None,
            write_deferred: false,
            answers: vec![],
            replies: vec![],
        }
    }
    fn answer(mut self, args: &str, output: &str) -> Self {
        self.answers.push((args.into(), output.into()));
        self
    }
    fn bytes(output: &[u8]) -> Self {
        Self {
            output: output.into(),
            ..Self::new("")
        }
    }
    fn failed(error: ExecutionError) -> Self {
        Self {
            failure: Some(error),
            ..Self::new("")
        }
    }
    fn with_code(mut self, code: i32) -> Self {
        self.code = Some(code);
        self
    }
}
fn completed(output: &[u8], code: Option<i32>) -> Completion {
    Completion {
        code,
        signal: None,
        stdout: output.into(),
        stderr: vec![],
        truncated: false,
        cancellation_deferred: false,
    }
}
impl Transport for Fixture {
    fn docker_is_podman(&self) -> bool {
        self.shim
    }
    fn container(
        &self,
        executable: &str,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        if cancel.requested() {
            return Err(ExecutionError::Cancelled);
        }
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        if args == ["buildx", "version"] && self.build_cache.is_none() {
            return Err(ExecutionError::Disabled("buildx unavailable".into()));
        }
        if self.cancel_du && args.len() > 2 && args[0] == "buildx" && args[1] == "du" {
            // Cancellation arriving mid-discovery aborts instead of
            // degrading to a partial plan.
            cancel.cancel();
            return Err(ExecutionError::Cancelled);
        }
        if self.fail_du && args.len() > 2 && args[0] == "buildx" && args[1] == "du" {
            // A Podman-backed `docker` answers `buildx version` but
            // rejects Docker-only probe flags.
            return Err(ExecutionError::Failed(completed(
                b"Error: unknown flag: --builder",
                Some(125),
            )));
        }
        if let Some(du) = self
            .du
            .as_ref()
            .filter(|_| args.len() > 2 && args[1] == "du")
        {
            return Ok(du.clone());
        }
        self.calls
            .lock()
            .unwrap()
            .push((executable.into(), args.into(), write));
        if write {
            if let Some(error) = &self.write_failure {
                return Err(error.clone());
            }
        }
        let joined = args
            .iter()
            .map(|arg| arg.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
        if !write {
            if let Some((_, reply)) = self
                .replies
                .iter()
                .find(|(prefix, _)| joined.starts_with(prefix.as_str()))
            {
                return reply.clone();
            }
            if let Some((_, output)) = self
                .answers
                .iter()
                .find(|(prefix, _)| joined.starts_with(prefix.as_str()))
            {
                return Ok(completed(output.as_bytes(), self.code));
            }
            if [
                "container ",
                "volume ",
                "image inspect",
                "image ls --no-trunc --format",
            ]
            .iter()
            .any(|prefix| joined.starts_with(prefix))
            {
                return Ok(completed(&[], self.code));
            }
        }
        Ok(Completion {
            cancellation_deferred: write && self.write_deferred,
            ..completed(
                if write || args.first().is_some_and(|arg| arg == "version") {
                    &[]
                } else if args.first().is_some_and(|arg| arg == "buildx") {
                    self.build_cache.as_deref().unwrap_or("").as_bytes()
                } else {
                    &self.output
                },
                self.write_code.filter(|_| write).or(self.code),
            )
        })
    }
}
fn ignore(_: Progress) {}

#[test]
fn docker_podman_shim_is_unavailable_to_queries() {
    let cancel = Cancellation::default();
    let mut shim = Fixture::new("");
    shim.shim = true;
    let mut backend = Container::docker(shim);
    assert!(matches!(
        backend.detect(&cancel),
        Ok(Availability::Unavailable(reason))
            if reason.contains("Podman")
    ));
    // The Podman backend on the same host is unaffected.
    let mut podman = Container::podman(Fixture::new(""));
    assert_eq!(podman.detect(&cancel).unwrap(), Availability::Available);
}

#[test]
fn image_writes_reject_nonzero_manager_completion() {
    for kind in [ContainerKind::Docker, ContainerKind::Podman] {
        let mut backend = match kind {
            ContainerKind::Docker => Container::docker(Fixture::new("").with_code(23)),
            ContainerKind::Podman => Container::podman(Fixture::new("").with_code(23)),
        };
        let scope = kind.scope();
        let local = PackageId {
            backend: kind.id().into(),
            name: "sha256:0123456789abcdef".into(),
            architecture: std::env::consts::ARCH.into(),
            scope: scope.clone(),
            remote: Some(kind.store().into()),
            reference: Some("registry.example/app:tag".into()),
        };
        let offer = PackageId {
            backend: kind.id().into(),
            name: "registry.example/app:tag".into(),
            architecture: std::env::consts::ARCH.into(),
            scope,
            remote: Some("Container registry".into()),
            reference: Some("registry.example/app:tag".into()),
        };
        for operation in [
            Operation::Install(offer),
            Operation::Upgrade(local.clone()),
            Operation::Remove(local),
        ] {
            assert!(matches!(
                backend.execute(&operation, &Cancellation::default(), &mut |_| {}),
                Err(EngineError::Execution(ExecutionError::Failed(result)))
                    if result.code == Some(23)
            ));
        }
    }
}

#[test]
fn docker_build_cache_probe_failure_keeps_dangling_images() {
    let mut fixture = Fixture::new("sha256:0123456789abcdef\n");
    fixture.build_cache = Some(String::new());
    fixture.fail_du = true;
    let mut backend = Container::docker(fixture);
    let cancel = Cancellation::default();
    let plans = backend.cleanup(&cancel).unwrap();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].id.key, "dangling-images");
    // The cache plan was never offered, so it cannot execute.
    assert!(backend
        .execute(
            &Operation::Clean(CleanupId {
                backend: "docker".into(),
                key: "build-cache".into()
            }),
            &cancel,
            &mut ignore
        )
        .is_err());
    backend
        .execute(&Operation::Clean(plans[0].id.clone()), &cancel, &mut |_| {})
        .unwrap();
}

#[test]
fn an_empty_docker_build_cache_offers_no_cache_cleanup() {
    let mut fixture = Fixture::new("sha256:0123456789abcdef\n");
    fixture.build_cache = Some(String::new());
    let mut backend = Container::docker(fixture);
    let plans = backend.cleanup(&Cancellation::default()).unwrap();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].id.key, "dangling-images");
}

#[test]
fn docker_build_cache_cancellation_aborts_discovery() {
    let mut fixture = Fixture::new("sha256:0123456789abcdef\n");
    fixture.build_cache = Some(String::new());
    fixture.cancel_du = true;
    let mut backend = Container::docker(fixture);
    assert_eq!(
        backend.cleanup(&Cancellation::default()),
        Err(EngineError::Cancelled)
    );
}

#[test]
fn docker_build_cache_pins_builder_and_filters_each_reviewed_record() {
    let mut fixture = Fixture::new("");
    fixture.build_cache = Some(
        r#"{"ID":"cache1","Reclaimable":true,"Mutable":false,"Type":"regular"}
{"ID":"busy","Reclaimable":false,"Mutable":false}
{"ID":"mutable","Reclaimable":true,"Mutable":true}
{"ID":"frontend","Reclaimable":true,"Mutable":false,"Type":"frontend"}"#
            .into(),
    );
    let calls = fixture.calls.clone();
    let mut backend = Container::docker(fixture);
    let cancel = Cancellation::default();
    let plan = backend.cleanup(&cancel).unwrap().remove(0);
    assert_eq!(plan.id.key, "build-cache");
    assert!(plan.summary.starts_with("1 unused"));
    backend
        .execute(&Operation::Clean(plan.id.clone()), &cancel, &mut |_| {})
        .unwrap();
    let writes: Vec<_> = calls
        .lock()
        .unwrap()
        .iter()
        .filter(|call| call.2)
        .cloned()
        .collect();
    assert_eq!(writes.len(), 1);
    assert_eq!(
        writes[0].1,
        [
            "buildx",
            "prune",
            "--builder",
            "default",
            "--force",
            "--filter",
            "id=cache1",
            "--filter",
            "immutable=true",
            "--filter",
            "inuse=false"
        ]
    );
    backend.cleanup(&cancel).unwrap();
    backend.transport.build_cache = Some(String::new());
    assert!(backend
        .execute(&Operation::Clean(plan.id), &cancel, &mut |_| {})
        .is_err());
    assert_eq!(
        calls.lock().unwrap().iter().filter(|call| call.2).count(),
        1
    );
}

#[test]
fn cleanup_revalidates_exact_images_and_never_forces_removal() {
    for kind in [ContainerKind::Docker, ContainerKind::Podman] {
        let fixture = Fixture::new("sha256:0123456789abcdef\nsha256:0123456789abcdef\n");
        let calls = fixture.calls.clone();
        let mut backend = Container::docker(fixture);
        backend.kind = kind;
        let cancel = Cancellation::default();
        let plans = backend.cleanup(&cancel).unwrap();
        assert_eq!(plans.len(), 1);
        assert!(plans[0].summary.starts_with("1 untagged"));
        backend
            .execute(&Operation::Clean(plans[0].id.clone()), &cancel, &mut ignore)
            .unwrap();
        let calls = calls.lock().unwrap();
        // Listed for the preview and again right before removing.
        let listed: Vec<_> = calls
            .iter()
            .filter(|call| call.1[0] == "image" && call.1.iter().any(|arg| arg == "dangling=true"))
            .collect();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].1, listed[1].1);
        let last = calls.last().unwrap();
        assert_eq!(last.1, ["image", "rm", "sha256:0123456789abcdef"]);
        assert_eq!(calls.iter().filter(|call| call.2).count(), 1);
    }
}

#[test]
fn cleanup_rejects_stale_missing_foreign_and_invalid_plans() {
    let cancel = Cancellation::default();
    let mut backend = Container::docker(Fixture::new("0123456789abcdef\n"));
    let id = CleanupId {
        backend: "docker".into(),
        key: "dangling-images".into(),
    };
    assert!(backend
        .execute(&Operation::Clean(id.clone()), &cancel, &mut |_| {})
        .is_err());
    backend.cleanup(&cancel).unwrap();
    backend.transport.output = b"fedcba9876543210\n".to_vec();
    assert!(backend
        .execute(&Operation::Clean(id.clone()), &cancel, &mut |_| {})
        .is_err());
    assert!(backend
        .transport
        .calls
        .lock()
        .unwrap()
        .iter()
        .all(|call| !call.2));
    let foreign = CleanupId {
        backend: "podman".into(),
        ..id
    };
    // The reviewed images are still valid, but not for the other manager.
    backend.transport.output = b"0123456789abcdef\n".to_vec();
    assert!(matches!(
        backend.execute(&Operation::Clean(foreign), &cancel, &mut ignore),
        Err(EngineError::NotFound)
    ));
    assert!(backend
        .transport
        .calls
        .lock()
        .unwrap()
        .iter()
        .all(|call| !call.2));
    for fixture in [
        Fixture::new("--force"),
        Fixture::bytes(&[0xff]),
        Fixture::new("").with_code(1),
    ] {
        assert!(Container::docker(fixture).cleanup(&cancel).is_err());
    }
    assert!(Container::docker(Fixture::new(""))
        .cleanup(&cancel)
        .unwrap()
        .is_empty());
}

#[test]
fn identities_and_references_reject_option_injection() {
    assert!(safe_id("sha256:0123456789abcdef"));
    assert!(!safe_id("0123456789a"), "a hex ID still needs 12 digits");
    assert!(!safe_id("0123456789ag"), "a long ID must still be hex");
    assert!(!safe_id("--force"));
    assert!(safe_reference("registry.example/team/app:latest"));
    assert!(!safe_reference("--all"));
    assert!(!safe_reference("app name:latest"));
}

#[test]
fn docker_inventory_groups_tags_by_immutable_id_and_removes_exactly() {
    let fixture = Fixture::new(
        r#"{"ID":"sha256:0123456789abcdef","Repository":"registry.example/app","Tag":"latest","Digest":"sha256:aaaa","Size":"42MB","CreatedSince":"2 days ago"}
{"ID":"sha256:0123456789abcdef","Repository":"registry.example/app","Tag":"stable","Digest":"sha256:aaaa","Size":"42MB","CreatedSince":"2 days ago"}
{"ID":"sha256:0123456789abcdef","Repository":"registry.example/app","Tag":"latest","Digest":"sha256:aaaa","Size":"42MB","CreatedSince":"2 days ago"}
{"ID":"sha256:fedcba9876543210","Repository":"<none>","Tag":"<none>","Digest":"<none>","Size":"9MB","CreatedSince":"3 days ago"}"#,
    );
    let calls = fixture.calls.clone();
    let mut backend = Container::docker(fixture);
    let cancel = Cancellation::default();
    assert!(backend.capabilities().contains(&Capability::Clean));
    assert!(backend.capabilities().contains(&Capability::Upgrade));
    assert_eq!(backend.detect(&cancel).unwrap(), Availability::Available);
    let images = backend.installed(&cancel).unwrap();
    assert_eq!(images.len(), 2);
    assert_eq!(images[0].id.scope, Scope::System);
    assert_eq!(images[0].id.remote.as_deref(), Some("Docker daemon"));
    assert_eq!(
        images[0].id.reference.as_deref(),
        Some("registry.example/app:latest")
    );
    // A tag listed twice is shown once.
    assert!(images[0].summary.starts_with(
        "Tags: registry.example/app:latest, registry.example/app:stable. Digests: sha256:aaaa. "
    ));
    assert!(images[1].summary.starts_with("Dangling"));
    backend
        .execute(
            &Operation::Remove(images[1].id.clone()),
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    let calls = calls.lock().unwrap();
    let (_, args, write) = calls.last().unwrap();
    assert!(*write);
    assert_eq!(args, &["image", "rm", "sha256:fedcba9876543210"]);
}

#[test]
fn podman_pull_is_user_scoped_and_cancellation_is_typed() {
    let fixture = Fixture::new(
        r#"{"ID":"0123456789abcdef","Repository":"quay.io/team/app","Tag":"1","Digest":"sha256:bbbb","Size":"12MB","CreatedSince":"now"}"#,
    );
    let calls = fixture.calls.clone();
    let mut backend = Container::podman(fixture);
    let cancel = Cancellation::default();
    let image = backend.installed(&cancel).unwrap().remove(0);
    assert!(matches!(image.id.scope, Scope::User { .. }));
    assert_eq!(image.id.remote.as_deref(), Some("rootless Podman storage"));
    backend
        .execute(&Operation::Upgrade(image.id), &cancel, &mut |_| {})
        .unwrap();
    let calls = calls.lock().unwrap();
    let (engine, args, write) = calls.last().unwrap();
    assert_eq!(engine, "podman");
    assert_eq!(args, &["pull", "quay.io/team/app:1"]);
    assert!(*write);
    drop(calls);
    cancel.cancel();
    assert_eq!(backend.installed(&cancel), Err(EngineError::Cancelled));
}

#[test]
fn explicit_container_search_can_pull_a_new_reference_without_shells() {
    let fixture = Fixture::new("");
    let calls = fixture.calls.clone();
    let mut backend = Container::docker(fixture).with_remote_offers(true);
    let cancel = Cancellation::default();
    let offer = backend
        .search("registry.example/team/App:Preview", &cancel)
        .unwrap()
        .remove(0);
    assert!(offer.installed_version.is_none());
    assert_eq!(
        offer.id.reference.as_deref(),
        Some("registry.example/team/App:Preview")
    );
    assert!(backend
        .details(&offer.id, &cancel)
        .unwrap()
        .description
        .contains("registry.example/team/App:Preview"));
    backend
        .execute(&Operation::Install(offer.id), &cancel, &mut |_| {})
        .unwrap();
    let calls = calls.lock().unwrap();
    let (_, args, write) = calls.last().unwrap();
    assert_eq!(args, &["pull", "registry.example/team/App:Preview"]);
    assert!(*write);
}

#[test]
fn detection_distinguishes_missing_stopped_and_broken_engines() {
    let cancel = Cancellation::default();
    let mut missing = Container::docker(Fixture::failed(ExecutionError::Disabled(
        "Docker not found".into(),
    )));
    assert_eq!(
        missing.detect(&cancel).unwrap(),
        Availability::Unavailable("Docker not found".into())
    );

    let mut stopped_result = completed(&[], Some(1));
    stopped_result.stderr = b"cannot connect to daemon\nmore detail".into();
    let mut stopped = Container::docker(Fixture::failed(ExecutionError::Failed(stopped_result)));
    assert!(matches!(
        stopped.detect(&cancel).unwrap(),
        Availability::Unavailable(reason)
            if reason == "Docker is installed but unavailable: cannot connect to daemon"
    ));

    let mut broken = Container::podman(Fixture::failed(ExecutionError::Io(
        "synthetic transport failure".into(),
    )));
    assert!(matches!(
        broken.detect(&cancel),
        Err(EngineError::Execution(ExecutionError::Io(message)))
            if message == "synthetic transport failure"
    ));
}

#[test]
fn malformed_inventory_is_never_an_empty_success() {
    let cancel = Cancellation::default();
    let cases = [
        Fixture::new("").with_code(1),
        Fixture::bytes(&[0xff, 0xfe]),
        Fixture::new("not-json"),
        Fixture::new(r#"{"Repository":"example/app","Tag":"latest"}"#),
    ];
    for fixture in cases {
        let mut backend = Container::docker(fixture);
        assert!(backend.installed(&cancel).is_err());
    }
}

#[test]
fn absent_image_fields_never_appear_as_searchable_tags_or_digests() {
    for absent in ["", "<none>", "<none>:<none>"] {
        let inventory = serde_json::json!({
            "ID": "0123456789abcdef",
            "Repository": absent,
            "Tag": "stable",
            "Digest": absent,
            "CreatedSince": "nine weeks ago",
        })
        .to_string();
        let mut backend = Container::docker(Fixture::new(&inventory));
        let cancel = Cancellation::default();
        let rows = backend.installed(&cancel).expect("inventory without tags");
        let id = &rows[0].id;
        assert_eq!(id.reference, None);
        assert!(!rows[0].summary.contains("Digests"));
        // All three independent fields identify the same real row.
        for query in ["456789abcdef", "untagged image", "nine weeks ago"] {
            let found = backend.search(query, &cancel).expect("search inventory");
            assert_eq!(found.len(), 1, "{query}");
            assert_eq!(&found[0].id, id, "{query}");
        }
    }
}

#[test]
fn details_search_and_operations_preserve_exact_local_identity() {
    let fixture = Fixture::new(
        r#"{"ID":"sha256:0123456789abcdef","Repository":"example/app","Tag":"latest","Digest":"sha256:aaaa","Size":"42MB","CreatedSince":"2 days ago"}"#,
    );
    let calls = fixture.calls.clone();
    let mut backend = Container::docker(fixture).with_remote_offers(true);
    let cancel = Cancellation::default();
    assert!(backend.search("does-not-match", &cancel).unwrap().len() == 1);
    let packages = backend.search("example/app:latest", &cancel).unwrap();
    assert_eq!(
        packages.len(),
        1,
        "an installed exact tag is not offered twice"
    );
    let package = packages[0].clone();
    let details = backend.details(&package.id, &cancel).unwrap();
    assert!(details.description.contains("Immutable ID"));
    assert!(details.description.contains("example/app:latest"));

    let mut progress = vec![];
    backend
        .execute(
            &Operation::Remove(package.id.clone()),
            &cancel,
            &mut |message| progress.push(message),
        )
        .unwrap();
    assert!(
        matches!(&progress[0], Progress::Message(message) if message == "Removing Docker image")
    );
    let (_, args, write) = calls.lock().unwrap().last().unwrap().clone();
    assert_eq!(args, &["image", "rm", "sha256:0123456789abcdef"]);
    assert!(write);

    let mut untagged = package.id.clone();
    untagged.reference = None;
    assert!(matches!(
        backend.execute(&Operation::Upgrade(untagged), &cancel, &mut |_| {}),
        Err(EngineError::InvalidResponse { reason, .. })
            if reason == "a tagged image is required for pull"
    ));
    assert!(matches!(
        backend.execute(
            &Operation::Refresh {
                backend: "docker".into()
            },
            &cancel,
            &mut ignore
        ),
        Err(EngineError::Unsupported { .. })
    ));
}

#[test]
fn foreign_and_option_like_operations_fail_before_transport() {
    let mut backend = Container::podman(Fixture::new(""));
    let cancel = Cancellation::default();
    let base = PackageId {
        backend: "podman".into(),
        name: "0123456789abcdef".into(),
        architecture: "x86_64".into(),
        scope: Scope::User {
            uid: rustix::process::getuid().as_raw(),
        },
        remote: Some("rootless Podman storage".into()),
        reference: Some("example/app:latest".into()),
    };
    for id in [
        PackageId {
            backend: "docker".into(),
            ..base.clone()
        },
        PackageId {
            reference: Some("--all".into()),
            ..base.clone()
        },
        PackageId {
            name: "--force".into(),
            ..base
        },
    ] {
        assert!(backend
            .execute(&Operation::Remove(id), &cancel, &mut |_| {})
            .is_err());
    }
}

const STOPPED: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const RUNNING: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const USED: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const SPARE: &str = "4444444444444444444444444444444444444444444444444444444444444444";

/// A store with a stopped container, a running one, an image each uses,
/// a spare image, an untagged one and a volume nobody mounts.
fn busy_store() -> Fixture {
    Fixture::new("")
        .answer(
            "container ls --all --no-trunc --filter",
            &format!("{STOPPED}\tweb\tnginx:1\n"),
        )
        .answer("container ls --all --no-trunc --quiet", &format!("{STOPPED}\n{RUNNING}\n"))
        .answer("container inspect --size", "4096\n")
        // Docker names images with their prefix, Podman without.
        .answer("container inspect --format", &format!("sha256:{USED}\n{USED}\n"))
        .answer(
            "image ls --no-trunc --format",
            &format!("sha256:{USED}\tnginx:1\nsha256:{SPARE}\tredis:7\nsha256:{SPARE}\tredis:latest\nsha256:{SPARE}\tredis invalid:7\nsha256:{STOPPED}\t<none>:<none>\n"),
        )
        .answer("image inspect --format", "1000000\n")
        .answer("volume ls", "pgdata\n")
}

#[test]
fn stopped_containers_unused_images_and_volumes_are_offered_with_sizes() {
    let cancel = Cancellation::default();
    let mut backend = Container::podman(busy_store());
    let plans = backend.cleanup(&cancel).unwrap();
    let keys: Vec<_> = plans.iter().map(|plan| plan.id.key.as_str()).collect();
    assert_eq!(
        keys,
        ["stopped-containers", "unused-images", "unused-volumes"]
    );
    let (containers, images, volumes) = (&plans[0], &plans[1], &plans[2]);
    assert_eq!(containers.kind, CleanupKind::Unused);
    assert!(
        containers.preview.ends_with("\nweb (nginx:1)"),
        "{}",
        containers.preview
    );
    assert_eq!(containers.bytes, Some(4096));
    // The image a container uses stays, whichever way its ID is written.
    assert!(
        images.preview.ends_with("\nredis:7\nredis:latest"),
        "{}",
        images.preview
    );
    // Two tags of one image count its size once.
    assert_eq!(images.bytes, Some(1_000_000));
    assert_eq!(images.summary, "2 images no container uses");
    // Volumes may hold the only copy of something: never in Clean all,
    // and with no size to tell.
    assert_eq!(volumes.kind, CleanupKind::Data);
    assert!(!volumes.kind.in_clean_all());
    assert!(CleanupKind::Unused.in_clean_all());
    assert_eq!(volumes.bytes, None);
    let calls = backend.transport.calls.clone();
    for (plan, removal) in [
        (containers, vec!["container", "rm", STOPPED]),
        (images, vec!["image", "rm", "redis:7", "redis:latest"]),
        (volumes, vec!["volume", "rm", "pgdata"]),
    ] {
        backend
            .execute(&Operation::Clean(plan.id.clone()), &cancel, &mut ignore)
            .unwrap();
        let last = calls.lock().unwrap().last().unwrap().clone();
        assert_eq!(last.1, removal);
        assert!(last.2, "removals write");
        // Each reviewed list is used once.
        assert!(matches!(
            backend.execute(&Operation::Clean(plan.id.clone()), &cancel, &mut ignore),
            Err(EngineError::NotFound)
        ));
    }
}

#[test]
fn an_older_pull_that_lost_its_tag_goes_by_its_digest() {
    let cancel = Cancellation::default();
    let digest = format!("sha256:{SPARE}");
    let mut backend = Container::podman(
        Fixture::new("")
            .answer("container ls --all --no-trunc --quiet", "")
            .answer(
                "image ls --no-trunc --format",
                &format!("sha256:{USED}\trust:<none>\t{digest}\nsha256:{SPARE}\tlocal:<none>\t<none>\nsha256:{SPARE}\tother:<none>\tsha512:abcd\nsha256:{STOPPED}\t<none>:<none>\t{digest}\n"),
            )
            .answer("image inspect --format", "1000000\n"),
    );
    let plans = backend.cleanup(&cancel).unwrap();
    let images = plans
        .iter()
        .find(|plan| plan.id.key == "unused-images")
        .unwrap();
    // One without a digest has nothing to go by, and one without a
    // name is a dangling image.
    assert!(
        images.preview.ends_with(&format!("\nrust@{digest}")),
        "{}",
        images.preview
    );
    assert_eq!(images.summary, "1 images no container uses");
    backend
        .execute(&Operation::Clean(images.id.clone()), &cancel, &mut ignore)
        .unwrap();
    let calls = backend.transport.calls.lock().unwrap().clone();
    let listing = calls
        .iter()
        .find(|call| {
            call.1
                .starts_with(&["image".into(), "ls".into(), "--no-trunc".into()])
        })
        .unwrap();
    assert_eq!(listing.1.last(), Some(&OsString::from("--digests")));
    assert_eq!(
        calls.last().unwrap().1,
        ["image", "rm", &format!("rust@{digest}")].map(OsString::from)
    );
}

#[test]
fn unused_things_that_changed_since_the_review_are_kept() {
    let cancel = Cancellation::default();
    for (key, prefix, now) in [
        (
            "stopped-containers",
            "container ls --all --no-trunc --filter",
            "",
        ),
        ("unused-images", "image ls --no-trunc --format", ""),
        ("unused-volumes", "volume ls", ""),
    ] {
        let mut backend = Container::docker(busy_store());
        backend.cleanup(&cancel).unwrap();
        backend
            .transport
            .answers
            .insert(0, (prefix.into(), now.into()));
        let error = backend
            .execute(
                &Operation::Clean(CleanupId {
                    backend: "docker".into(),
                    key: key.into(),
                }),
                &cancel,
                &mut ignore,
            )
            .unwrap_err();
        assert!(error.to_string().contains("changed"), "{key}: {error}");
        assert!(backend
            .transport
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|call| !call.2));
    }
    // A removal the engine refuses, such as a container that started.
    let mut refused = busy_store();
    refused.write_code = Some(1);
    let mut backend = Container::docker(refused);
    backend.cleanup(&cancel).unwrap();
    assert!(matches!(
        backend.execute(
            &Operation::Clean(CleanupId {
                backend: "docker".into(),
                key: "stopped-containers".into(),
            }),
            &cancel,
            &mut ignore,
        ),
        Err(EngineError::Execution(ExecutionError::Failed(_)))
    ));
}

#[test]
fn a_list_that_got_shorter_since_the_review_removes_what_is_left() {
    let cancel = Cancellation::default();
    let mut backend = Container::podman(busy_store());
    let reviewed = backend.cleanup(&cancel).unwrap().remove(1);
    // redis:latest came into use.
    backend.transport.answers.insert(
        0,
        (
            "image ls --no-trunc --format".into(),
            format!("sha256:{USED}\tnginx:1\nsha256:{SPARE}\tredis:7\n"),
        ),
    );
    let current = backend.cleanup(&cancel).unwrap().remove(1);
    assert_ne!(reviewed, current);
    assert!(backend.cleanup_still_reviewed(&reviewed, &current));
    assert!(backend.cleanup_still_reviewed(&current, &current));
    // A longer list, or a different one, needs a new review.
    assert!(!backend.cleanup_still_reviewed(&current, &reviewed));
    let reworded = CleanupItem {
        preview: current.preview.replacen("Removes", "Deletes", 1),
        ..current.clone()
    };
    assert!(!backend.cleanup_still_reviewed(&reviewed, &reworded));
    let other = CleanupItem {
        id: CleanupId {
            backend: "podman".into(),
            key: "build-cache".into(),
        },
        ..current.clone()
    };
    let other_reviewed = CleanupItem {
        id: other.id.clone(),
        ..reviewed.clone()
    };
    assert!(!backend.cleanup_still_reviewed(&other_reviewed, &other));
    // Dangling images removed by something else leave the rest.
    let dangling = |preview: &str| CleanupItem {
        id: CleanupId {
            backend: "podman".into(),
            key: "dangling-images".into(),
        },
        preview: preview.into(),
        ..current.clone()
    };
    assert!(backend.cleanup_still_reviewed(
        &dangling("Removes these untagged images.\naaa\nbbb"),
        &dangling("Removes these untagged images.\nbbb")
    ));
    // A preview with no list can't be told apart.
    let unlisted = CleanupItem {
        preview: "Removes these images.".into(),
        ..current.clone()
    };
    assert!(!backend.cleanup_still_reviewed(&reviewed, &unlisted));
    backend
        .execute(&Operation::Clean(current.id.clone()), &cancel, &mut ignore)
        .unwrap();
    let last = backend
        .transport
        .calls
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last.1, ["image", "rm", "redis:7"]);
    // One that showed up after the last check isn't removed.
    let mut backend = Container::podman(busy_store());
    backend.cleanup(&cancel).unwrap();
    backend
        .transport
        .answers
        .insert(0, ("volume ls".into(), "pgdata\nother\n".into()));
    backend
        .execute(
            &Operation::Clean(CleanupId {
                backend: "podman".into(),
                key: "unused-volumes".into(),
            }),
            &cancel,
            &mut ignore,
        )
        .unwrap();
    let last = backend
        .transport
        .calls
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last.1, ["volume", "rm", "pgdata"]);
}

#[test]
fn a_list_that_fails_or_looks_wrong_leaves_the_other_tasks() {
    let cancel = Cancellation::default();
    for (prefix, output) in [
        ("volume ls", "-rf\n"),
        ("volume ls", "data base\n"),
        (
            "container ls --all --no-trunc --filter",
            "not-an-id\tweb\tnginx\n",
        ),
        ("container ls --all --no-trunc --quiet", "not-an-id\n"),
        ("image ls --no-trunc --format", "not-an-id\tredis:7\n"),
        (
            "image ls --no-trunc --format",
            &[0xffu8 as char].iter().collect::<String>(),
        ),
    ] {
        let mut backend = Container::docker(busy_store());
        backend
            .transport
            .answers
            .insert(0, (prefix.into(), output.into()));
        let plans = backend.cleanup(&cancel).unwrap();
        assert_eq!(plans.len(), 2, "{prefix}: {output}");
    }
    // Without sizes, a task still shows, with no size.
    let mut backend = Container::docker(busy_store());
    backend
        .transport
        .answers
        .insert(0, ("image inspect --format".into(), "lots\n".into()));
    backend
        .transport
        .answers
        .insert(0, ("container inspect --size".into(), "".into()));
    let plans = backend.cleanup(&cancel).unwrap();
    assert_eq!(plans[0].bytes, Some(0));
    assert_eq!(plans[1].bytes, None);
    // A store that answers nothing fails the whole check.
    let mut backend = Container::docker(busy_store());
    backend.transport.code = Some(1);
    assert!(backend.cleanup(&cancel).is_err());
    // No containers: every tagged image is unused.
    let mut backend = Container::docker(busy_store());
    backend.transport.answers.insert(
        0,
        ("container ls --all --no-trunc --quiet".into(), "".into()),
    );
    let plans = backend.cleanup(&cancel).unwrap();
    assert!(plans[1]
        .preview
        .ends_with("\nnginx:1\nredis:7\nredis:latest"));
    // A list that can't be read, or isn't text, leaves the other tasks.
    for (prefix, reply, left) in [
        (
            "container ls --all --no-trunc --filter",
            completed(b"", Some(1)),
            ["unused-images", "unused-volumes"],
        ),
        (
            "container ls --all --no-trunc --quiet",
            completed(b"", Some(1)),
            ["stopped-containers", "unused-volumes"],
        ),
        (
            "container inspect --format",
            completed(b"", Some(1)),
            ["stopped-containers", "unused-volumes"],
        ),
        (
            "image ls --no-trunc --format",
            Completion {
                truncated: true,
                ..completed(b"", Some(0))
            },
            ["stopped-containers", "unused-volumes"],
        ),
        (
            "volume ls",
            completed(&[0xff, 0xfe], Some(0)),
            ["stopped-containers", "unused-images"],
        ),
    ] {
        let mut backend = Container::docker(busy_store());
        backend.transport.replies.push((prefix.into(), Ok(reply)));
        let plans = backend.cleanup(&cancel).unwrap();
        let keys: Vec<_> = plans.iter().map(|plan| plan.id.key.as_str()).collect();
        assert_eq!(keys, left, "{prefix}");
    }
    // A stopped container shows its name alone without an image, and
    // its short ID without a name.
    let mut backend = Container::docker(busy_store());
    backend.transport.answers.insert(
        0,
        (
            "container ls --all --no-trunc --filter".into(),
            format!("{STOPPED}\tweb\t\n{RUNNING}\t\t\n"),
        ),
    );
    let plans = backend.cleanup(&cancel).unwrap();
    let preview = &plans[0].preview;
    assert!(preview.ends_with("\nweb\n222222222222"), "{preview}");
    // Cancelling during an extra task stops them all.
    let mut backend = Container::docker(busy_store());
    backend
        .transport
        .replies
        .push(("volume ls".into(), Err(ExecutionError::Cancelled)));
    assert!(matches!(
        backend.cleanup(&cancel),
        Err(EngineError::Cancelled)
    ));
    // Cancelling stops every task.
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(matches!(
        Container::docker(busy_store()).cleanup(&cancelled),
        Err(EngineError::Cancelled)
    ));
}

#[test]
fn build_cache_sizes_add_up_however_docker_writes_them() {
    let mut fixture = Fixture::new("");
    fixture.build_cache = Some(
        r#"{"ID":"one","Reclaimable":true,"Mutable":false,"Size":2048}
{"ID":"two","Reclaimable":true,"Mutable":false,"Size":"4.096kB"}"#
            .into(),
    );
    let plans = Container::docker(fixture.clone())
        .cleanup(&Cancellation::default())
        .unwrap();
    assert_eq!(plans[0].bytes, Some(6144));
    fixture.build_cache = Some(
        r#"{"ID":"one","Reclaimable":true,"Mutable":false,"Size":2048}
{"ID":"two","Reclaimable":true,"Mutable":false}"#
            .into(),
    );
    let plans = Container::docker(fixture)
        .cleanup(&Cancellation::default())
        .unwrap();
    assert_eq!(plans[0].bytes, None);
}

fn cache_plan(fixture: Fixture) -> (Container<Fixture>, CleanupId) {
    let mut fixture = fixture;
    fixture.build_cache = Some(r#"{"ID":"cache1","Reclaimable":true,"Mutable":false}"#.into());
    let mut backend = Container::docker(fixture);
    let plan = backend.cleanup(&Cancellation::default()).unwrap().remove(0);
    assert_eq!(plan.id.key, "build-cache");
    (backend, plan.id)
}

#[test]
fn build_cache_requires_docker_and_an_available_plugin() {
    let mut fixture = Fixture::new("");
    fixture.build_cache = Some(r#"{"ID":"cache1","Reclaimable":true,"Mutable":false}"#.into());
    let cancel = Cancellation::default();
    for mut backend in [
        Container::podman(fixture),
        Container::docker(Fixture::new("")),
    ] {
        let plans = backend
            .cleanup(&cancel)
            .expect("other cleanup remains available");
        assert!(plans.iter().all(|plan| plan.id.key != "build-cache"));
        assert!(backend
            .transport
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|call| !call.1.iter().any(|arg| arg == "du")));
    }
}

#[test]
fn a_write_that_cannot_be_stopped_reports_deferred_cancellation() {
    let (mut backend, id) = cache_plan(Fixture::new(""));
    backend.transport.write_deferred = true;
    let result = backend
        .execute(&Operation::Clean(id), &Cancellation::default(), &mut ignore)
        .expect("native manager completes its cleanup");
    assert!(result.cancellation_deferred);
}

#[test]
fn build_cache_revalidation_rejects_failed_and_malformed_answers() {
    let cancel = Cancellation::default();
    let cases: [(Completion, &str); 4] = [
        (completed(b"", Some(1)), ""),
        (completed(&[0xff], Some(0)), "invalid utf-8"),
        (completed(b"not json", Some(0)), "expected ident"),
        (
            completed(
                br#"{"ID":"bad id!","Reclaimable":true,"Mutable":false}"#,
                Some(0),
            ),
            "invalid build cache ID",
        ),
    ];
    for (answer, reason) in cases {
        let (mut backend, id) = cache_plan(Fixture::new(""));
        backend.transport.du = Some(answer);
        let error = backend
            .execute(&Operation::Clean(id), &cancel, &mut ignore)
            .unwrap_err();
        if reason.is_empty() {
            assert!(matches!(
                error,
                EngineError::Execution(ExecutionError::Failed(result)) if result.code == Some(1)
            ));
        } else {
            assert!(
                matches!(
                    &error,
                    EngineError::InvalidResponse { backend, reason: got }
                        if backend == "docker" && got.contains(reason)
                ),
                "{error:?}"
            );
        }
        assert!(backend
            .transport
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|call| !call.2));
    }
    // A truncated answer is never trusted either.
    let (mut backend, id) = cache_plan(Fixture::new(""));
    let mut truncated = completed(
        br#"{"ID":"cache1","Reclaimable":true,"Mutable":false}"#,
        Some(0),
    );
    truncated.truncated = true;
    backend.transport.du = Some(truncated);
    assert!(matches!(
        backend.execute(&Operation::Clean(id), &cancel, &mut ignore),
        Err(EngineError::Execution(ExecutionError::Failed(_)))
    ));
}

#[test]
fn build_cache_prune_failures_are_reported() {
    let cancel = Cancellation::default();
    let (mut backend, id) = cache_plan(Fixture::new(""));
    backend.transport.write_failure = Some(ExecutionError::Io("prune failed".into()));
    assert_eq!(
        backend.execute(&Operation::Clean(id), &cancel, &mut ignore),
        Err(EngineError::Execution(ExecutionError::Io(
            "prune failed".into()
        )))
    );
    let (mut backend, id) = cache_plan(Fixture::new(""));
    backend.transport.write_code = Some(1);
    assert!(matches!(
        backend.execute(&Operation::Clean(id), &cancel, &mut ignore),
        Err(EngineError::Execution(ExecutionError::Failed(result))) if result.code == Some(1)
    ));
    // The approved plan was consumed, so it cannot be retried blindly.
    let id = CleanupId {
        backend: "docker".into(),
        key: "build-cache".into(),
    };
    assert_eq!(
        backend.execute(&Operation::Clean(id), &cancel, &mut ignore),
        Err(EngineError::NotFound)
    );
}

#[test]
fn dangling_image_removal_failures_are_reported() {
    let cancel = Cancellation::default();
    let mut fixture = Fixture::new("sha256:0123456789abcdef\n");
    fixture.write_code = Some(2);
    let mut backend = Container::podman(fixture);
    let plan = backend.cleanup(&cancel).unwrap().remove(0);
    assert_eq!(plan.title, "Dangling Podman images");
    let mut messages = vec![];
    let result = backend.execute(&Operation::Clean(plan.id), &cancel, &mut |message| {
        messages.push(message)
    });
    assert!(matches!(
        result,
        Err(EngineError::Execution(ExecutionError::Failed(result))) if result.code == Some(2)
    ));
    assert_eq!(
        messages,
        [Progress::Message("Removing dangling Podman images…".into())]
    );
    // A failing engine never yields an empty cleanup plan.
    assert_eq!(
        Container::docker(Fixture::failed(ExecutionError::Io("down".into()))).cleanup(&cancel),
        Err(EngineError::Execution(ExecutionError::Io("down".into())))
    );
}

#[test]
fn detection_falls_back_to_stdout_for_the_diagnostic() {
    let cancel = Cancellation::default();
    let quiet = completed(b"Error: podman socket missing\nhint", Some(125));
    let mut backend = Container::podman(Fixture::failed(ExecutionError::Failed(quiet)));
    assert_eq!(
        backend.detect(&cancel).unwrap(),
        Availability::Unavailable(
            "Podman is installed but unavailable: Error: podman socket missing".into()
        )
    );
    let silent = completed(b"", Some(1));
    let mut backend = Container::docker(Fixture::failed(ExecutionError::Failed(silent)));
    assert_eq!(
        backend.detect(&cancel).unwrap(),
        Availability::Unavailable(
            "Docker is installed but unavailable: engine is not ready".into()
        )
    );
}

#[test]
fn pulls_require_a_matching_safe_reference_and_report_progress() {
    let cancel = Cancellation::default();
    let fixture = Fixture::new("");
    let calls = fixture.calls.clone();
    let mut backend = Container::docker(fixture);
    let offer = PackageId {
        backend: "docker".into(),
        name: "registry.example/app:tag".into(),
        architecture: std::env::consts::ARCH.into(),
        scope: Scope::System,
        remote: Some("Container registry".into()),
        reference: Some("registry.example/app:tag".into()),
    };
    for bad in [
        PackageId {
            backend: "podman".into(),
            ..offer.clone()
        },
        PackageId {
            reference: Some("registry.example/other:tag".into()),
            ..offer.clone()
        },
        PackageId {
            name: "-registry".into(),
            reference: Some("-registry".into()),
            ..offer.clone()
        },
    ] {
        assert_eq!(
            backend.execute(&Operation::Install(bad.clone()), &cancel, &mut ignore),
            Err(EngineError::InvalidResponse {
                backend: "docker".into(),
                reason: "foreign or invalid container pull reference".into(),
            })
        );
        if bad.reference.as_deref() == Some(bad.name.as_str()) {
            assert!(backend.details(&bad, &cancel).is_err());
        }
    }
    assert!(calls.lock().unwrap().is_empty());
    let mut messages = vec![];
    backend
        .execute(&Operation::Install(offer), &cancel, &mut |message| {
            messages.push(message)
        })
        .unwrap();
    assert_eq!(
        messages,
        [Progress::Message(
            "Pulling registry.example/app:tag with Docker".into()
        )]
    );
}

#[test]
fn removing_an_untagged_image_names_its_short_id() {
    let cancel = Cancellation::default();
    let mut backend = Container::docker(Fixture::new(""));
    let id = PackageId {
        backend: "docker".into(),
        name: "sha256:fedcba9876543210ffff".into(),
        architecture: std::env::consts::ARCH.into(),
        scope: Scope::System,
        remote: Some("Docker daemon".into()),
        reference: None,
    };
    let mut messages = vec![];
    backend
        .execute(&Operation::Remove(id), &cancel, &mut |message| {
            messages.push(message)
        })
        .unwrap();
    assert_eq!(
        messages,
        [Progress::Message(
            "Removing dangling Docker image fedcba987654".into()
        )]
    );
}
