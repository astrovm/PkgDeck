//! Docker and Podman image adapters using their structured CLI output.
use super::{invalid, Transport};
use crate::{engine::*, package::*, process::*};
use serde_json::Value;
use std::{collections::BTreeMap, ffi::OsString};

const CAPABILITIES: &[Capability] = &[
    Capability::Search,
    Capability::Details,
    Capability::Installed,
    Capability::Install,
    Capability::Remove,
    Capability::Upgrade,
    Capability::Clean,
];
const IMAGE_FORMAT: &str = r#"{"ID":{{json .ID}},"Repository":{{json .Repository}},"Tag":{{json .Tag}},"Digest":{{json .Digest}},"Size":{{json .Size}},"CreatedSince":{{json .CreatedSince}}}"#;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContainerKind {
    Docker,
    Podman,
}

impl ContainerKind {
    fn id(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Docker => "Docker",
            Self::Podman => "Podman",
        }
    }
    fn scope(self) -> Scope {
        match self {
            // Docker's system daemon owns the image store even when its socket
            // grants an unprivileged caller access.
            Self::Docker => Scope::System,
            Self::Podman => Scope::User {
                uid: rustix::process::getuid().as_raw(),
            },
        }
    }
    fn store(self) -> &'static str {
        match self {
            Self::Docker => "Docker daemon",
            Self::Podman => "rootless Podman storage",
        }
    }
}

pub struct Container<T> {
    transport: T,
    kind: ContainerKind,
    remote_offers: bool,
    cleanup_images: Option<Vec<String>>,
    cleanup_build_cache: Option<Vec<String>>,
    /// The stopped containers, unused image tags and unused volumes the
    /// last preview listed, which a cleanup must find unchanged.
    cleanup_containers: Option<Vec<String>>,
    cleanup_unused_images: Option<Vec<String>>,
    cleanup_volumes: Option<Vec<String>>,
}

impl<T> Container<T> {
    pub fn docker(transport: T) -> Self {
        Self {
            transport,
            kind: ContainerKind::Docker,
            remote_offers: false,
            cleanup_images: None,
            cleanup_build_cache: None,
            cleanup_containers: None,
            cleanup_unused_images: None,
            cleanup_volumes: None,
        }
    }
    pub fn podman(transport: T) -> Self {
        Self {
            transport,
            kind: ContainerKind::Podman,
            remote_offers: false,
            cleanup_images: None,
            cleanup_build_cache: None,
            cleanup_containers: None,
            cleanup_unused_images: None,
            cleanup_volumes: None,
        }
    }
    pub fn with_remote_offers(mut self, enabled: bool) -> Self {
        self.remote_offers = enabled;
        self
    }
}

#[derive(Default)]
struct Image {
    id: String,
    references: Vec<String>,
    digests: Vec<String>,
    size: String,
    created: String,
}

fn field<'a>(value: &'a Value, names: &[&str]) -> Option<&'a str> {
    names
        .iter()
        .find_map(|name| value.get(*name).and_then(Value::as_str))
        .map(str::trim)
        .filter(|text| !text.is_empty() && *text != "<none>" && *text != "<none>:<none>")
}

fn safe_id(value: &str) -> bool {
    let hex = value.strip_prefix("sha256:").unwrap_or(value);
    hex.len() >= 12 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn safe_reference(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && !value.chars().any(char::is_whitespace)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-/:@[]".contains(&byte))
}

/// An image ID without its `sha256:` prefix, which Podman leaves out.
fn bare_id(id: &str) -> &str {
    id.strip_prefix("sha256:").unwrap_or(id)
}

fn short_id(id: &str) -> &str {
    let id = id.strip_prefix("sha256:").unwrap_or(id);
    id.get(..12).unwrap_or(id)
}

impl<T: Transport> Container<T> {
    fn call(
        &self,
        args: &[&str],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, EngineError> {
        Ok(self.transport.container(
            self.kind.id(),
            &args.iter().map(OsString::from).collect::<Vec<_>>(),
            cancel,
            write,
        )?)
    }

    // Pin the default builder for both preview and execution; changing the user's
    // selected builder must never redirect an already approved cleanup.
    /// The reclaimable records and, when every one says, what they take.
    fn build_cache(
        &self,
        cancel: &Cancellation,
    ) -> Result<(Vec<String>, Option<u64>), EngineError> {
        let text = self.text(
            &["buildx", "du", "--builder", "default", "--format=json"],
            cancel,
        )?;
        let mut ids = Vec::new();
        let mut bytes = Some(0);
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let value: Value =
                serde_json::from_str(line).map_err(|error| invalid(self.kind.id(), error))?;
            if value.get("Reclaimable").and_then(Value::as_bool) != Some(true)
                || value.get("Mutable").and_then(Value::as_bool) != Some(false)
                || matches!(field(&value, &["Type"]), Some("internal" | "frontend"))
            {
                continue;
            }
            let id = field(&value, &["ID"])
                .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))
                .ok_or_else(|| invalid(self.kind.id(), "invalid build cache ID"))?;
            // A byte count, or a size as `docker` prints one ("4.096kB").
            let size = match value.get("Size") {
                Some(Value::Number(size)) => size.as_u64(),
                Some(Value::String(size)) => crate::disk::parse_size(size),
                _ => None,
            };
            bytes = bytes.zip(size).map(|(total, size)| total + size);
            ids.push(id.to_owned());
        }
        ids.sort();
        ids.dedup();
        Ok((ids, bytes))
    }

    /// A read that must succeed in full, as text.
    fn text(&self, args: &[&str], cancel: &Cancellation) -> Result<String, EngineError> {
        let result = self.call(args, cancel, false)?;
        if result.code != Some(0) || result.truncated {
            return Err(ExecutionError::Failed(result).into());
        }
        String::from_utf8(result.stdout).map_err(|error| invalid(self.kind.id(), error))
    }

    fn write(&self, args: &[&str], cancel: &Cancellation) -> Result<OperationOutcome, EngineError> {
        let result = self.call(args, cancel, true)?;
        if result.code != Some(0) {
            return Err(ExecutionError::Failed(result).into());
        }
        Ok(OperationOutcome {
            cancellation_deferred: result.cancellation_deferred,
        })
    }

    /// The sum of the byte counts `args` followed by `ids` prints, one per
    /// line, such as image or container sizes. Unknown when any is missing.
    fn total(&self, args: &[&str], ids: &[String], cancel: &Cancellation) -> Option<u64> {
        let mut args = args.to_vec();
        args.extend(ids.iter().map(String::as_str));
        self.text(&args, cancel)
            .ok()?
            .lines()
            .map(|line| line.trim().parse::<u64>().ok())
            .sum()
    }

    /// Containers that aren't running, by full ID, each with how to show it:
    /// "name (image)".
    fn stopped_containers(
        &self,
        cancel: &Cancellation,
    ) -> Result<Vec<(String, String)>, EngineError> {
        let text = self.text(
            &[
                "container",
                "ls",
                "--all",
                "--no-trunc",
                "--filter",
                "status=exited",
                "--filter",
                "status=created",
                "--format",
                "{{.ID}}\t{{.Names}}\t{{.Image}}",
            ],
            cancel,
        )?;
        let mut containers = Vec::new();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let mut fields = line.split('\t').map(str::trim);
            let id = fields.next().unwrap_or_default();
            if !safe_id(id) {
                return Err(invalid(self.kind.id(), "invalid container ID"));
            }
            let name = fields
                .next()
                .filter(|name| !name.is_empty())
                .unwrap_or(short_id(id));
            let shown = match fields.next().filter(|image| !image.is_empty()) {
                Some(image) => format!("{name} ({image})"),
                None => name.to_owned(),
            };
            containers.push((id.to_owned(), shown));
        }
        containers.sort();
        containers.dedup();
        Ok(containers)
    }

    /// The images some container, running or not, was made from.
    fn images_in_use(&self, cancel: &Cancellation) -> Result<Vec<String>, EngineError> {
        let containers = self.text(
            &["container", "ls", "--all", "--no-trunc", "--quiet"],
            cancel,
        )?;
        let containers: Vec<_> = containers
            .lines()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .collect();
        if containers.is_empty() {
            return Ok(vec![]);
        }
        if !containers.iter().all(|id| safe_id(id)) {
            return Err(invalid(self.kind.id(), "invalid container ID"));
        }
        let mut args = vec!["container", "inspect", "--format", "{{.Image}}"];
        args.extend(containers);
        Ok(self
            .text(&args, cancel)?
            .lines()
            .map(|id| bare_id(id.trim()).to_owned())
            .filter(|id| !id.is_empty())
            .collect())
    }

    /// Tagged images no container uses, as `repository:tag` with the image
    /// ID behind each. Untagged ones are the dangling-image task's.
    fn unused_images(&self, cancel: &Cancellation) -> Result<Vec<(String, String)>, EngineError> {
        let used = self.images_in_use(cancel)?;
        let text = self.text(
            &[
                "image",
                "ls",
                "--no-trunc",
                "--format",
                "{{.ID}}\t{{.Repository}}:{{.Tag}}\t{{.Digest}}",
                "--digests",
            ],
            cancel,
        )?;
        let mut images = Vec::new();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let mut fields = line.split('\t').map(str::trim);
            let (id, reference) = (
                fields.next().unwrap_or_default(),
                fields.next().unwrap_or_default(),
            );
            if !safe_id(id) {
                return Err(invalid(self.kind.id(), "invalid image ID"));
            }
            // A newer pull takes the tag from the image before it, which
            // keeps its name and digest: it goes by those.
            let digest = fields.next().unwrap_or_default();
            let untagged = reference
                .strip_suffix(":<none>")
                .filter(|name| *name != "<none>" && digest.starts_with("sha256:"))
                .map(|name| format!("{name}@{digest}"));
            let reference = untagged.as_deref().unwrap_or(reference);
            if reference.contains("<none>")
                || !safe_reference(reference)
                || used.iter().any(|used| used == bare_id(id))
            {
                continue;
            }
            images.push((reference.to_owned(), id.to_owned()));
        }
        images.sort();
        images.dedup();
        Ok(images)
    }

    /// Volumes no container uses, by name.
    fn unused_volumes(&self, cancel: &Cancellation) -> Result<Vec<String>, EngineError> {
        let text = self.text(
            &["volume", "ls", "--quiet", "--filter", "dangling=true"],
            cancel,
        )?;
        let mut volumes = Vec::new();
        for name in text.lines().map(str::trim).filter(|name| !name.is_empty()) {
            if !name.starts_with(|c: char| c.is_ascii_alphanumeric())
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
            {
                return Err(invalid(self.kind.id(), "invalid volume name"));
            }
            volumes.push(name.to_owned());
        }
        volumes.sort();
        volumes.dedup();
        Ok(volumes)
    }

    fn dangling_images(&self, cancel: &Cancellation) -> Result<Vec<String>, EngineError> {
        let text = self.text(
            &[
                "image",
                "ls",
                "--filter",
                "dangling=true",
                "--no-trunc",
                "--quiet",
            ],
            cancel,
        )?;
        let mut ids = Vec::new();
        for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
            if !safe_id(line) {
                return Err(invalid(self.kind.id(), "invalid dangling image ID"));
            }
            ids.push(line.to_owned());
        }
        ids.sort();
        ids.dedup();
        Ok(ids)
    }

    fn inventory(&self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        let result = self.call(
            &[
                "image",
                "ls",
                "--all",
                "--digests",
                "--no-trunc",
                "--format",
                IMAGE_FORMAT,
            ],
            cancel,
            false,
        )?;
        if result.code != Some(0) {
            return Err(ExecutionError::Failed(result).into());
        }
        let text =
            String::from_utf8(result.stdout).map_err(|error| invalid(self.kind.id(), error))?;
        let mut images: BTreeMap<String, Image> = BTreeMap::new();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let value: Value = serde_json::from_str(line).map_err(|error| {
                invalid(self.kind.id(), format!("invalid image metadata: {error}"))
            })?;
            let id = field(&value, &["ID", "Id", "IDString"])
                .filter(|id| safe_id(id))
                .ok_or_else(|| invalid(self.kind.id(), "image metadata has no valid immutable ID"))?
                .to_owned();
            let image = images.entry(id.clone()).or_insert_with(|| Image {
                id,
                ..Image::default()
            });
            let repository = field(&value, &["Repository"]);
            let tag = field(&value, &["Tag"]);
            if let (Some(repository), Some(tag)) = (repository, tag) {
                let reference = format!("{repository}:{tag}");
                if safe_reference(&reference) && !image.references.contains(&reference) {
                    image.references.push(reference);
                }
            }
            if let Some(digest) = field(&value, &["Digest"]) {
                if !image.digests.iter().any(|existing| existing == digest) {
                    image.digests.push(digest.into());
                }
            }
            if image.size.is_empty() {
                image.size = field(&value, &["Size", "VirtualSize"])
                    .unwrap_or("Size unavailable")
                    .into();
            }
            if image.created.is_empty() {
                image.created = field(&value, &["CreatedSince", "CreatedAt", "Created"])
                    .unwrap_or("Creation time unavailable")
                    .into();
            }
        }
        Ok(images
            .into_values()
            .map(|mut image| {
                image.references.sort();
                image.digests.sort();
                let reference = image.references.first().cloned();
                let display_name = reference
                    .clone()
                    .unwrap_or_else(|| format!("Untagged image {}", short_id(&image.id)));
                let status = if image.references.is_empty() {
                    "Dangling".into()
                } else {
                    format!("Tags: {}", image.references.join(", "))
                };
                let digest = if image.digests.is_empty() {
                    String::new()
                } else {
                    format!(". Digests: {}", image.digests.join(", "))
                };
                Package {
                    id: PackageId {
                        backend: self.kind.id().into(),
                        name: image.id.clone(),
                        architecture: std::env::consts::ARCH.into(),
                        scope: self.kind.scope(),
                        remote: Some(self.kind.store().into()),
                        reference,
                    },
                    display_name,
                    summary: format!(
                        "{status}{digest}. {}, created {}",
                        image.size, image.created
                    ),
                    installed_version: Some(short_id(&image.id).into()),
                    // A registry digest is not queried during inventory: claiming
                    // an update from a mutable tag would be misleading. Pull stays
                    // available as an explicit refresh action in the Installed view.
                    candidate_version: None,
                    update: UpdateAvailability::Unknown,
                    icon: None,
                    component_ids: vec![],
                    homepages: vec![],
                    adopt_with: None,
                    waiting_until: None,
                }
            })
            .collect())
    }

    fn validate_local(&self, id: &PackageId) -> Result<(), EngineError> {
        if id.backend != self.kind.id()
            || id.scope != self.kind.scope()
            || !safe_id(&id.name)
            || id
                .reference
                .as_deref()
                .is_some_and(|value| !safe_reference(value))
        {
            return Err(invalid(
                self.kind.id(),
                "foreign or invalid container image identity",
            ));
        }
        Ok(())
    }
    fn validate_pull(&self, id: &PackageId) -> Result<(), EngineError> {
        if id.backend != self.kind.id()
            || id.scope != self.kind.scope()
            || id.reference.as_deref() != Some(id.name.as_str())
            || !safe_reference(&id.name)
        {
            return Err(invalid(
                self.kind.id(),
                "foreign or invalid container pull reference",
            ));
        }
        Ok(())
    }
}

impl<T: Transport> Container<T> {
    /// Remove the stopped containers, unused images or unused volumes the
    /// reviewed preview listed that are still stopped or unused. Nothing is
    /// forced: a container that started, or an image or volume that came
    /// into use, stays. `None` for any other task.
    fn clean_unused(
        &mut self,
        key: &str,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Option<OperationOutcome>, EngineError> {
        let (planned, current, args, what) = match key {
            "stopped-containers" => (
                self.cleanup_containers.take(),
                self.stopped_containers(cancel)
                    .map(|found| found.into_iter().map(|(id, _)| id).collect::<Vec<_>>()),
                ["container", "rm"],
                "stopped containers",
            ),
            "unused-images" => (
                self.cleanup_unused_images.take(),
                self.unused_images(cancel).map(|found| {
                    found
                        .into_iter()
                        .map(|(reference, _)| reference)
                        .collect::<Vec<_>>()
                }),
                ["image", "rm"],
                "unused images",
            ),
            "unused-volumes" => (
                self.cleanup_volumes.take(),
                self.unused_volumes(cancel),
                ["volume", "rm"],
                "unused volumes",
            ),
            _ => return Ok(None),
        };
        let current = current?;
        let planned: Vec<_> = planned
            .ok_or(EngineError::NotFound)?
            .into_iter()
            .filter(|planned| current.contains(planned))
            .collect();
        if planned.is_empty() {
            return Err(EngineError::Refused {
                backend: self.kind.id().into(),
                refusal: Refusal::CleanupChanged,
            });
        }
        progress(Progress::Message(format!(
            "Removing {what} from {}…",
            self.kind.label()
        )));
        let mut args = args.to_vec();
        args.extend(planned.iter().map(String::as_str));
        Ok(Some(self.write(&args, cancel)?))
    }
}

impl<T: Transport> Backend for Container<T> {
    fn id(&self) -> &str {
        self.kind.id()
    }
    /// A container that started, or an image or volume that came into use
    /// or was removed, while the list was reviewed leaves the rest still
    /// safe to remove.
    fn cleanup_still_reviewed(&self, reviewed: &CleanupItem, current: &CleanupItem) -> bool {
        if reviewed == current {
            return true;
        }
        // The first line says what happens to them, the rest list them.
        fn said(preview: &str) -> Option<&str> {
            preview.split_once('\n').map(|(said, _)| said)
        }
        fn listed(preview: &str) -> Vec<&str> {
            preview
                .split_once('\n')
                .map_or(vec![], |(_, listed)| listed.lines().collect())
        }
        matches!(
            current.id.key.as_str(),
            "dangling-images" | "stopped-containers" | "unused-images" | "unused-volumes"
        ) && said(&reviewed.preview).is_some()
            && said(&reviewed.preview) == said(&current.preview)
            && only_fewer(reviewed, current, listed)
    }
    fn capabilities(&self) -> &[Capability] {
        CAPABILITIES
    }
    fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
        // A Podman-provided `docker` wrapper shares Podman's image store.
        // Registering both would duplicate every image and fail Docker-only
        // probes (for example `buildx du --builder`); stay unregistered so
        // Podman remains the single source of truth. Explicit `--from docker`
        // still surfaces this status instead of failing each query.
        if self.kind == ContainerKind::Docker && self.transport.docker_is_podman() {
            return Ok(Availability::Unavailable(
                "The docker command on this system is Podman. Use the Podman source instead."
                    .into(),
            ));
        }
        // `version` answers from the client and, for Docker, the daemon; `info`
        // also computes storage statistics and takes seconds on large stores.
        match self.call(&["version", "--format", "{{json .}}"], cancel, false) {
            Ok(_) => Ok(Availability::Available),
            Err(EngineError::Execution(ExecutionError::Disabled(reason))) => {
                Ok(Availability::Unavailable(reason))
            }
            Err(EngineError::Execution(ExecutionError::Failed(result))) => {
                let diagnostic = if result.stderr.is_empty() {
                    &result.stdout
                } else {
                    &result.stderr
                };
                let diagnostic = String::from_utf8_lossy(diagnostic);
                let diagnostic = diagnostic.lines().next().unwrap_or("engine is not ready");
                Ok(Availability::Unavailable(format!(
                    "{} is installed but unavailable: {diagnostic}",
                    self.kind.label()
                )))
            }
            Err(error) => Err(error),
        }
    }
    fn search(&mut self, query: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        let query = query.trim();
        let folded = query.to_ascii_lowercase();
        let mut packages: Vec<_> = self
            .inventory(cancel)?
            .into_iter()
            .filter(|image| {
                image.id.name.to_ascii_lowercase().contains(&folded)
                    || image.display_name.to_ascii_lowercase().contains(&folded)
                    || image.summary.to_ascii_lowercase().contains(&folded)
            })
            .collect();
        if self.remote_offers
            && safe_reference(query)
            && !packages
                .iter()
                .any(|image| image.id.reference.as_deref() == Some(query))
        {
            packages.push(Package {
                id: PackageId {
                    backend: self.kind.id().into(),
                    name: query.into(),
                    architecture: std::env::consts::ARCH.into(),
                    scope: self.kind.scope(),
                    remote: Some("Container registry".into()),
                    reference: Some(query.into()),
                },
                display_name: query.into(),
                summary: format!("Pull image with {}", self.kind.label()),
                installed_version: None,
                candidate_version: Some("Registry".into()),
                update: UpdateAvailability::Unknown,
                icon: None,
                component_ids: vec![],
                homepages: vec![],
                adopt_with: None,
                waiting_until: None,
            });
        }
        Ok(packages)
    }
    fn installed(&mut self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        self.inventory(cancel)
    }
    fn cleanup(&mut self, cancel: &Cancellation) -> Result<Vec<CleanupItem>, EngineError> {
        let (backend, label) = (self.kind.id(), self.kind.label());
        let item =
            |key: &str, kind, title: String, summary: String, preview: String, bytes| CleanupItem {
                id: CleanupId {
                    backend: backend.into(),
                    key: key.into(),
                },
                kind,
                title,
                summary,
                preview,
                bytes,
                restorable: false,
            };
        self.cleanup_images = None;
        let images = self.dangling_images(cancel)?;
        let mut items = if images.is_empty() {
            vec![]
        } else {
            vec![item(
                "dangling-images",
                CleanupKind::PackageCache,
                format!("Dangling {label} images"),
                format!("{} untagged images in {}", images.len(), self.kind.store()),
                format!("Removes these untagged images. Images used by containers are kept. Shared layers may remain.\n{}", images.join("\n")),
                self.total(&["image", "inspect", "--format", "{{.Size}}"], &images, cancel),
            )]
        };
        self.cleanup_images = Some(images);
        // The newer tasks are extras: one that fails to list leaves the
        // others, and only cancelling stops them all.
        fn optional<V>(result: Result<V, EngineError>) -> Result<Option<V>, EngineError> {
            match result {
                Err(EngineError::Cancelled) => Err(EngineError::Cancelled),
                other => Ok(other.ok()),
            }
        }
        self.cleanup_containers = None;
        if let Some(containers) = optional(self.stopped_containers(cancel))? {
            let ids: Vec<_> = containers.iter().map(|(id, _)| id.clone()).collect();
            if !ids.is_empty() {
                items.push(item(
                    "stopped-containers",
                    CleanupKind::Unused,
                    format!("Stopped {label} containers"),
                    format!("{} containers that aren't running", ids.len()),
                    format!("Removes these containers and the files they changed. Running containers are kept.\n{}", containers.iter().map(|(_, shown)| shown.as_str()).collect::<Vec<_>>().join("\n")),
                    self.total(&["container", "inspect", "--size", "--format", "{{.SizeRw}}"], &ids, cancel),
                ));
            }
            self.cleanup_containers = Some(ids);
        }
        self.cleanup_unused_images = None;
        if let Some(unused) = optional(self.unused_images(cancel))? {
            let references: Vec<_> = unused
                .iter()
                .map(|(reference, _)| reference.clone())
                .collect();
            if !references.is_empty() {
                let mut ids: Vec<_> = unused.iter().map(|(_, id)| id.clone()).collect();
                ids.sort();
                ids.dedup();
                items.push(item(
                    "unused-images",
                    CleanupKind::Unused,
                    format!("Unused {label} images"),
                    format!("{} images no container uses", references.len()),
                    format!("Removes these images. They come back with a pull or a build. Shared layers may remain.\n{}", references.join("\n")),
                    self.total(&["image", "inspect", "--format", "{{.Size}}"], &ids, cancel),
                ));
            }
            self.cleanup_unused_images = Some(references);
        }
        self.cleanup_volumes = None;
        if let Some(volumes) = optional(self.unused_volumes(cancel))? {
            if !volumes.is_empty() {
                items.push(item(
                    "unused-volumes",
                    CleanupKind::Data,
                    format!("Unused {label} volumes"),
                    format!("{} volumes no container uses", volumes.len()),
                    format!("Deletes these volumes and everything in them, such as databases. This can't be undone.\n{}", volumes.join("\n")),
                    None,
                ));
            }
            self.cleanup_volumes = Some(volumes);
        }
        self.cleanup_build_cache = None;
        // Buildx is an optional Docker plugin. Older installations retain image
        // cleanup without claiming unsupported cache cleanup is available, and
        // a failing cache probe (for example a Podman-backed `docker` whose
        // `buildx version` succeeds but rejects `--builder`) must never
        // discard the dangling-image plan either.
        if self.kind == ContainerKind::Docker
            && self
                .call(&["buildx", "version"], cancel, false)
                .is_ok_and(|result| result.code == Some(0))
        {
            match self.build_cache(cancel) {
                Ok((ids, bytes)) => {
                    if !ids.is_empty() {
                        items.push(item(
                            "build-cache",
                            CleanupKind::PackageCache,
                            "Docker build cache".into(),
                            format!("{} unused records in the default builder", ids.len()),
                            format!("Removes unused build cache from the default builder. Later builds may take longer. Some shared storage may remain.\n{}", ids.join("\n")),
                            bytes,
                        ));
                    }
                    self.cleanup_build_cache = Some(ids);
                }
                Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
                Err(_) => {}
            }
        }
        Ok(items)
    }
    fn details(
        &mut self,
        id: &PackageId,
        cancel: &Cancellation,
    ) -> Result<PackageDetails, EngineError> {
        if id.reference.as_deref() == Some(id.name.as_str()) {
            self.validate_pull(id)?;
            return Ok(PackageDetails {
                package: Package {
                    id: id.clone(),
                    display_name: id.name.clone(),
                    summary: format!("Pull image with {}", self.kind.label()),
                    installed_version: None,
                    candidate_version: Some("Registry".into()),
                    update: UpdateAvailability::Unknown,
                    icon: None,
                    component_ids: vec![],
                    homepages: vec![],
                    adopt_with: None,
                    waiting_until: None,
                },
                description: format!(
                    "Pull {} into {}. The container engine downloads it and verifies its digest.",
                    id.name,
                    self.kind.store()
                ),
                homepage: None,
                dependencies: vec![],
                data: None,
            });
        }
        self.validate_local(id)?;
        let package = self
            .inventory(cancel)?
            .into_iter()
            .find(|package| package.id == *id)
            .ok_or(EngineError::NotFound)?;
        let reference = package.id.reference.as_deref().unwrap_or("No tag");
        Ok(PackageDetails {
            description: format!(
                "{} image in {}. Immutable ID: {}. Pull reference: {reference}.",
                self.kind.label(),
                self.kind.store(),
                package.id.name
            ),
            homepage: None,
            dependencies: vec![],
            package,
            data: None,
        })
    }
    fn execute(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        if let Operation::Clean(id) = operation {
            if id.backend == self.kind.id()
                && id.key == "build-cache"
                && self.kind == ContainerKind::Docker
            {
                let planned = self
                    .cleanup_build_cache
                    .clone()
                    .ok_or(EngineError::NotFound)?;
                if planned.is_empty() || self.build_cache(cancel)?.0 != planned {
                    return Err(EngineError::Refused {
                        backend: self.kind.id().into(),
                        refusal: Refusal::CleanupChanged,
                    });
                }
                self.cleanup_build_cache = None;
                let mut deferred = false;
                for record in planned {
                    let filter = format!("id={record}");
                    let result = self.call(
                        &[
                            "buildx",
                            "prune",
                            "--builder",
                            "default",
                            "--force",
                            "--filter",
                            &filter,
                            "--filter",
                            "immutable=true",
                            "--filter",
                            "inuse=false",
                        ],
                        cancel,
                        true,
                    )?;
                    if result.code != Some(0) {
                        return Err(ExecutionError::Failed(result).into());
                    }
                    deferred |= result.cancellation_deferred;
                }
                return Ok(OperationOutcome {
                    cancellation_deferred: deferred,
                });
            }
            if id.backend == self.kind.id() {
                if let Some(outcome) = self.clean_unused(&id.key, cancel, progress)? {
                    return Ok(outcome);
                }
            }
            if id.backend != self.kind.id() || id.key != "dangling-images" {
                return Err(EngineError::NotFound);
            }
            let planned = self.cleanup_images.clone().ok_or(EngineError::NotFound)?;
            let current = self.dangling_images(cancel)?;
            if current != planned || planned.is_empty() {
                return Err(EngineError::Refused {
                    backend: self.kind.id().into(),
                    refusal: Refusal::CleanupChanged,
                });
            }
            self.cleanup_images = None;
            progress(Progress::Message(format!(
                "Removing dangling {} images…",
                self.kind.label()
            )));
            let mut args = vec!["image", "rm"];
            args.extend(planned.iter().map(String::as_str));
            return self.write(&args, cancel);
        }
        let (id, pull) = match operation {
            Operation::Remove(id) => (id, false),
            Operation::Install(id) | Operation::Upgrade(id) => (id, true),
            _ => return Err(self.unsupported(operation.capability())),
        };
        if matches!(operation, Operation::Install(_)) {
            self.validate_pull(id)?;
        } else {
            self.validate_local(id)?;
        }
        let (args, message) = if pull {
            let reference = id
                .reference
                .as_deref()
                .ok_or_else(|| invalid(self.kind.id(), "a tagged image is required for pull"))?;
            (
                vec!["pull", reference],
                format!("Pulling {reference} with {}", self.kind.label()),
            )
        } else if id.reference.is_none() {
            (
                vec!["image", "rm", id.name.as_str()],
                format!(
                    "Removing dangling {} image {}",
                    self.kind.label(),
                    short_id(&id.name)
                ),
            )
        } else {
            (
                vec!["image", "rm", id.name.as_str()],
                format!("Removing {} image", self.kind.label()),
            )
        };
        progress(Progress::Message(message));
        self.write(&args, cancel)
    }
}

#[cfg(test)]
#[path = "container_tests.rs"]
mod tests;
