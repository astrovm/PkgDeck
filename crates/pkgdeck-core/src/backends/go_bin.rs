//! Programs installed globally with `go install`.
//!
//! Only the directory `go install` writes to is managed: GOBIN, else the
//! first GOPATH entry's `bin`. Each Go executable there is a row named after
//! its file; the build info Go embeds (`go version -m`) says which package
//! and module version it was built from. Project modules are never touched.
use super::{availability, bytes, invalid, NativeTransport, Transport};
use crate::{engine::*, package::*, process::*};
use serde::Deserialize;
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
};

const ID: &str = "go";
const CAPABILITIES: &[Capability] = &[
    Capability::Search,
    Capability::Details,
    Capability::Installed,
    Capability::Install,
    Capability::Remove,
    Capability::Upgrade,
];
/// What `go version -m` prints for a main module built from local source.
const DEVEL: &str = "(devel)";

pub struct GoBinaries<T = NativeTransport> {
    transport: T,
    /// Modules whose update check failed during the last query.
    errors: Vec<EngineError>,
}

/// One Go executable and the build info embedded in it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Binary {
    /// File name inside the bin directory.
    name: String,
    /// Toolchain it was built with, such as `go1.22.2`.
    toolchain: String,
    /// Main package path.
    path: Option<String>,
    /// Main module path and version (`(devel)` for local builds).
    module: Option<String>,
    version: Option<String>,
    /// A `=>` replacement: the module didn't come from its own path.
    replaced: bool,
}

impl Binary {
    /// The module version `go install <path>@latest` can move, if any.
    fn release(&self) -> Option<&str> {
        if self.replaced {
            return None;
        }
        self.version.as_deref().filter(|version| *version != DEVEL)
    }
}

/// `go list -m -json` output, one object per query.
#[derive(Deserialize, Debug)]
struct ModuleInfo {
    #[serde(rename = "Path", default)]
    path: String,
    #[serde(rename = "Version", default)]
    version: Option<String>,
    #[serde(rename = "Error", default)]
    error: Option<ModuleError>,
}
#[derive(Deserialize, Debug)]
struct ModuleError {
    #[serde(rename = "Err", default)]
    err: String,
}

/// A file name in the bin directory.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with(['-', '.'])
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

/// A Go package path such as `golang.org/x/tools/cmd/stringer`: a
/// lowercase domain-like first element, then conservative path elements.
fn valid_path(path: &str) -> bool {
    let elements: Vec<&str> = path.split('/').collect();
    let first = elements[0];
    path.len() <= 256
        && elements.len() >= 2
        && elements.len() <= 16
        && first.contains('.')
        && first
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-".contains(&b))
        && elements.iter().all(|element| {
            !element.is_empty()
                && !element.starts_with(['-', '.'])
                && !element.ends_with('.')
                && element
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._~+-".contains(&b))
        })
}

/// The file `go install` writes for a package: its last element, or the
/// one before a major version suffix (`example.com/tool/v2` → `tool`).
fn binary_name(path: &str) -> Option<&str> {
    let mut elements = path.rsplit('/');
    let last = elements.next()?;
    let major = last.strip_prefix('v').is_some_and(|n| {
        !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && !n.starts_with('0')
    });
    let name = if major {
        elements.next().filter(|_| path.contains('/'))?
    } else {
        last
    };
    valid_name(name).then_some(name)
}

/// Parse `go version -m` for files directly inside `dir`. Anything else,
/// including files in subdirectories, is skipped.
fn parse_build_info(text: &str, dir: &Path) -> Vec<Binary> {
    let prefix = format!("{}/", dir.display());
    let mut binaries: Vec<Binary> = vec![];
    // Whether detail lines belong to a file that is kept.
    let mut current = false;
    for line in text.lines() {
        if let Some(detail) = line.strip_prefix('\t') {
            let Some(binary) = binaries.last_mut().filter(|_| current) else {
                continue;
            };
            let fields: Vec<&str> = detail.split('\t').collect();
            match fields.as_slice() {
                ["path", path, ..] => binary.path = Some((*path).into()),
                ["mod", module, version, ..] => {
                    binary.module = Some((*module).into());
                    binary.version = Some((*version).into());
                }
                ["=>", ..] => binary.replaced = true,
                _ => {}
            }
            continue;
        }
        current = false;
        let Some((name, toolchain)) = line
            .strip_prefix(&prefix)
            .and_then(|rest| rest.split_once(": "))
        else {
            continue;
        };
        if valid_name(name) && !binaries.iter().any(|b| b.name == name) {
            binaries.push(Binary {
                name: name.into(),
                toolchain: toolchain.trim().into(),
                ..Binary::default()
            });
            current = true;
        }
    }
    binaries
}

/// `v1.2.3-pre+incompatible` → semver without the `v` and build metadata.
fn semver(version: &str) -> Option<semver::Version> {
    let version = version.strip_prefix('v')?;
    let version = version.split_once('+').map_or(version, |(v, _)| v);
    semver::Version::parse(version).ok()
}

/// A pseudo-version names a commit rather than a release:
/// `v0.0.0-20240101120000-abcdefabcdef` and its `-pre.0.` / `-0.` forms.
fn is_pseudo(version: &str) -> bool {
    let Some(parsed) = semver(version) else {
        return false;
    };
    let pre = parsed.pre.as_str();
    let mut parts = pre.rsplitn(3, ['-', '.']);
    let (Some(hash), Some(time)) = (parts.next(), parts.next()) else {
        return false;
    };
    time.len() == 14
        && time.bytes().all(|b| b.is_ascii_digit())
        && hash.len() == 12
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Whether `latest` is an update for `installed`. A commit (pseudo-version)
/// is never offered as one: only a newer release is.
fn newer(installed: &str, latest: &str) -> Option<bool> {
    let (from, to) = (semver(installed)?, semver(latest)?);
    if is_pseudo(latest) {
        return Some(false);
    }
    Some(to.cmp(&from) == Ordering::Greater)
}

fn user_scope() -> Scope {
    Scope::User {
        uid: rustix::process::getuid().as_raw(),
    }
}

fn pkg_go_dev(path: &str) -> String {
    format!("https://pkg.go.dev/{path}")
}

impl<T: Transport> GoBinaries<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            errors: vec![],
        }
    }

    fn go(&self, args: &[&str], cancel: &Cancellation) -> Result<String, EngineError> {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let output = bytes(ID, self.transport.dev_tool(ID, &args, cancel, false)?)?;
        String::from_utf8(output).map_err(|error| invalid(ID, error))
    }

    /// Where `go install` puts programs: GOBIN, else GOPATH's first entry.
    fn bin_dir(&self, cancel: &Cancellation) -> Result<PathBuf, EngineError> {
        let text = self.go(&["env", "-json", "GOBIN", "GOPATH"], cancel)?;
        let env: BTreeMap<String, String> =
            serde_json::from_str(&text).map_err(|error| invalid(ID, error))?;
        let absolute = |path: PathBuf| path.is_absolute().then_some(path);
        let dir = env
            .get("GOBIN")
            .filter(|dir| !dir.is_empty())
            .and_then(|dir| absolute(dir.into()))
            .or_else(|| {
                std::env::split_paths(env.get("GOPATH")?)
                    .find(|path| !path.as_os_str().is_empty())
                    .and_then(absolute)
                    .map(|path| path.join("bin"))
            })
            .ok_or_else(|| invalid(ID, "go env names neither GOBIN nor an absolute GOPATH"))?;
        // Normalized, so `go version` prints the same prefix back.
        Ok(dir.components().collect())
    }

    /// Every Go program in the bin directory, in one `go version` call.
    fn binaries(&self, dir: &Path, cancel: &Cancellation) -> Result<Vec<Binary>, EngineError> {
        if !dir.is_dir() {
            return Ok(vec![]);
        }
        let dir_arg = dir.to_string_lossy();
        let text = self.go(&["version", "-m", "--", &dir_arg], cancel)?;
        let mut found = parse_build_info(&text, dir);
        // Only regular files: never a symlink pointing somewhere else.
        found.retain(|binary| {
            std::fs::symlink_metadata(dir.join(&binary.name)).is_ok_and(|meta| meta.is_file())
        });
        found.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(found)
    }

    /// The build info of one file, or `None` when it isn't a Go program.
    fn probe(
        &self,
        dir: &Path,
        name: &str,
        cancel: &Cancellation,
    ) -> Result<Option<Binary>, EngineError> {
        let file = dir.join(name);
        if !std::fs::symlink_metadata(&file).is_ok_and(|meta| meta.is_file()) {
            return Ok(None);
        }
        let args: Vec<OsString> = vec!["version".into(), "-m".into(), "--".into(), file.into()];
        let output = match self.transport.dev_tool(ID, &args, cancel, false) {
            // `go version` fails for files without Go build info.
            Err(ExecutionError::Failed(_)) => return Ok(None),
            result => bytes(ID, result?)?,
        };
        let text = String::from_utf8_lossy(&output);
        Ok(parse_build_info(&text, dir)
            .into_iter()
            .find(|binary| binary.name == name))
    }

    /// `module@latest` for each module, in one `go list` call. Each answer
    /// is the latest version or the error Go reported for that module.
    fn latest(
        &self,
        modules: &[&str],
        cancel: &Cancellation,
    ) -> Result<BTreeMap<String, Result<String, String>>, EngineError> {
        if modules.is_empty() {
            return Ok(BTreeMap::new());
        }
        let queries: Vec<String> = modules.iter().map(|m| format!("{m}@latest")).collect();
        let mut args = vec!["list", "-m", "-e", "-json", "--"];
        args.extend(queries.iter().map(String::as_str));
        let text = self.go(&args, cancel)?;
        let mut answers = BTreeMap::new();
        for info in serde_json::Deserializer::from_str(&text).into_iter::<ModuleInfo>() {
            let info = info.map_err(|error| invalid(ID, error))?;
            let answer = match (info.error, info.version) {
                (Some(error), _) => Err(error.err),
                (None, Some(version)) if semver(&version).is_some() => Ok(version),
                (None, _) => Err("no version reported".into()),
            };
            answers.insert(info.path, answer);
        }
        Ok(answers)
    }

    fn package(binary: &Binary, candidate: Option<Option<String>>) -> Package {
        let summary = match (&binary.module, binary.version.as_deref()) {
            (Some(module), Some(DEVEL)) => {
                format!("Go program built from local source · {module}")
            }
            (Some(module), _) if binary.replaced => {
                format!("Go program · {module} (replaced)")
            }
            (Some(module), _) => format!("Go program · {module}"),
            (None, _) => "Go program without module information".into(),
        };
        Package {
            id: PackageId {
                backend: ID.into(),
                name: binary.name.clone(),
                architecture: "unknown".into(),
                scope: user_scope(),
                remote: None,
                reference: binary.path.clone(),
            },
            display_name: binary.name.clone(),
            summary,
            installed_version: Some(binary.version.clone().unwrap_or_else(|| "unknown".into())),
            update: match &candidate {
                Some(Some(_)) => UpdateAvailability::Available,
                Some(None) => UpdateAvailability::Current,
                None => UpdateAvailability::Unknown,
            },
            candidate_version: candidate.flatten(),
            icon: None,
            component_ids: vec![],
            homepages: binary.path.iter().map(|path| pkg_go_dev(path)).collect(),
            adopt_with: None,
            waiting_until: None,
        }
    }

    /// Installed rows; `check` asks the module proxy for newer releases.
    fn rows(&mut self, check: bool, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        self.errors.clear();
        let dir = self.bin_dir(cancel)?;
        let binaries = self.binaries(&dir, cancel)?;
        let answers = if check {
            let mut modules: Vec<&str> = binaries
                .iter()
                .filter(|binary| binary.release().is_some())
                .filter_map(|binary| binary.module.as_deref())
                .collect();
            modules.sort_unstable();
            modules.dedup();
            match self.latest(&modules, cancel) {
                Ok(answers) => answers,
                Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
                // Offline or an old Go: the programs are still listed.
                Err(error) => {
                    self.errors.push(error);
                    BTreeMap::new()
                }
            }
        } else {
            BTreeMap::new()
        };
        let mut reported = std::collections::BTreeSet::new();
        let rows = binaries
            .iter()
            .map(|binary| {
                let answer = binary
                    .release()
                    .zip(binary.module.as_deref())
                    .and_then(|(version, module)| Some((version, module, answers.get(module)?)));
                let candidate = match answer {
                    Some((version, _, Ok(latest))) => {
                        newer(version, latest).map(|newer| newer.then(|| latest.clone()))
                    }
                    Some((_, module, Err(error))) => {
                        if reported.insert(module) {
                            self.errors.push(invalid(
                                ID,
                                format!("could not check {module} for updates: {error}"),
                            ));
                        }
                        None
                    }
                    None => None,
                };
                Self::package(binary, candidate)
            })
            .collect();
        Ok(rows)
    }

    /// An exact install offer for a package path, verified against the
    /// module proxy: the longest prefix that is a module with a version.
    fn offer(&mut self, path: &str, cancel: &Cancellation) -> Result<Option<Package>, EngineError> {
        let Some(name) = binary_name(path) else {
            return Ok(None);
        };
        let prefixes: Vec<&str> = path
            .match_indices('/')
            .map(|(at, _)| &path[..at])
            .skip(1)
            .chain([path])
            .collect();
        let answers = match self.latest(&prefixes, cancel) {
            Ok(answers) => answers,
            Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
            Err(error) => {
                self.errors.push(error);
                return Ok(None);
            }
        };
        let Some((module, version)) = prefixes.iter().rev().find_map(|prefix| {
            let version = answers.get(*prefix)?.as_ref().ok()?;
            Some((*prefix, version.clone()))
        }) else {
            return Ok(None);
        };
        Ok(Some(Package {
            id: PackageId {
                backend: ID.into(),
                name: name.into(),
                architecture: "unknown".into(),
                scope: user_scope(),
                remote: None,
                reference: Some(path.into()),
            },
            display_name: name.into(),
            summary: format!("Install {path} with go install · {module}"),
            installed_version: None,
            candidate_version: Some(version),
            update: UpdateAvailability::Unknown,
            icon: None,
            component_ids: vec![],
            homepages: vec![pkg_go_dev(path)],
            adopt_with: None,
            waiting_until: None,
        }))
    }

    /// Run `go install <path>@latest`.
    fn install(
        &self,
        path: &str,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<bool, EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        let target = format!("{path}@latest");
        progress(Progress::Message(format!("Running go install {target}…")));
        let args: Vec<OsString> = vec!["install".into(), "--".into(), target.into()];
        let completion = self.transport.dev_tool(ID, &args, cancel, true)?;
        let deferred = completion.cancellation_deferred;
        bytes(ID, completion)?;
        Ok(deferred)
    }
}

impl<T: Transport> Backend for GoBinaries<T> {
    fn id(&self) -> &str {
        ID
    }
    fn capabilities(&self) -> &[Capability] {
        CAPABILITIES
    }
    fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
        availability(
            self.transport
                .dev_tool(ID, &["version".into()], cancel, false),
        )
    }
    fn query_errors(&self) -> Vec<EngineError> {
        self.errors.clone()
    }
    fn may_have(&self, name: &str) -> bool {
        valid_name(name) || valid_path(name)
    }
    fn search(&mut self, query: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        let query = query.trim();
        let mut rows: Vec<Package> = self
            .rows(false, cancel)?
            .into_iter()
            .filter(|row| {
                search_matches(&row.id.name, query)
                    || row
                        .id
                        .reference
                        .as_deref()
                        .is_some_and(|path| search_matches(path, query))
            })
            .collect();
        // A package path can be installed when it isn't already.
        if valid_path(query)
            && !rows
                .iter()
                .any(|row| row.id.reference.as_deref() == Some(query))
        {
            rows.extend(self.offer(query, cancel)?);
        }
        Ok(rows)
    }
    fn installed(&mut self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        self.rows(true, cancel)
    }
    fn details(
        &mut self,
        id: &PackageId,
        cancel: &Cancellation,
    ) -> Result<PackageDetails, EngineError> {
        if id.backend != ID || !valid_name(&id.name) {
            return Err(EngineError::NotFound);
        }
        let dir = self.bin_dir(cancel)?;
        let binary = self
            .probe(&dir, &id.name, cancel)?
            .ok_or(EngineError::NotFound)?;
        // Only this program's module is checked, and a failed check leaves
        // its update state unknown.
        let candidate = match (binary.release(), binary.module.as_deref()) {
            (Some(version), Some(module)) => match self.latest(&[module], cancel) {
                Ok(mut answers) => match answers.remove(module) {
                    Some(Ok(latest)) => {
                        newer(version, &latest).map(|newer| newer.then_some(latest))
                    }
                    _ => None,
                },
                Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
                Err(_) => None,
            },
            _ => None,
        };
        let package = Self::package(&binary, candidate);
        if package.id != *id {
            return Err(EngineError::NotFound);
        }
        let mut description = format!(
            "{} in {}, built with {}.",
            id.name,
            dir.display(),
            binary.toolchain
        );
        match (&binary.path, &binary.module) {
            (Some(path), Some(module)) => {
                description.push_str(&format!(
                    " Package {path} from module {module}. Updates run go install {path}@latest."
                ));
            }
            (Some(path), None) => description.push_str(&format!(" Package {path}.")),
            _ => {}
        }
        if binary.release().is_none() {
            description.push_str(
                " It wasn't installed from a published module version, so it isn't updated here.",
            );
        }
        Ok(PackageDetails {
            package,
            description,
            homepage: binary.path.as_deref().map(pkg_go_dev),
            dependencies: vec![],
            data: None,
        })
    }
    fn execute(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        let id = match operation {
            Operation::Install(id) | Operation::Upgrade(id) | Operation::Remove(id) => id,
            other => return Err(self.unsupported(other.capability())),
        };
        if id.backend != ID
            || !valid_name(&id.name)
            || id
                .reference
                .as_deref()
                .is_some_and(|path| !valid_path(path))
        {
            return Err(invalid(ID, "foreign or invalid Go program"));
        }
        let dir = self.bin_dir(cancel)?;
        let before = self.probe(&dir, &id.name, cancel)?;
        let fresh = Cancellation::default();
        let deferred = match operation {
            Operation::Install(_) => {
                let path = id
                    .reference
                    .as_deref()
                    .filter(|path| binary_name(path) == Some(id.name.as_str()))
                    .ok_or_else(|| invalid(ID, "install needs the program's package path"))?;
                let file = dir.join(&id.name);
                if std::fs::symlink_metadata(&file).is_ok()
                    && before.as_ref().and_then(|b| b.path.as_deref()) != Some(path)
                {
                    return Err(invalid(
                        ID,
                        format!(
                            "{} already exists and wasn't built from {path}; not replacing it",
                            file.display()
                        ),
                    ));
                }
                let deferred = self.install(path, cancel, progress)?;
                // Verify with a fresh read; writes may finish after cancellation.
                let after = self.probe(&dir, &id.name, &fresh)?;
                if after.and_then(|b| b.path).as_deref() != Some(path) {
                    return Err(invalid(
                        ID,
                        format!(
                            "go install finished, but {} is not in {}",
                            id.name,
                            dir.display()
                        ),
                    ));
                }
                deferred
            }
            Operation::Upgrade(_) => {
                let before = before.ok_or(EngineError::NotFound)?;
                let path = before
                    .path
                    .clone()
                    .filter(|path| id.reference.as_deref().is_none_or(|r| r == path))
                    .ok_or(EngineError::NotFound)?;
                let (Some(version), Some(module)) = (before.release(), before.module.as_deref())
                else {
                    return Err(invalid(
                        ID,
                        format!(
                            "{} wasn't installed from a published module version; reinstall it with go install",
                            id.name
                        ),
                    ));
                };
                if binary_name(&path) != Some(id.name.as_str()) {
                    return Err(invalid(
                        ID,
                        format!(
                            "{} was renamed; go install would write a separate file",
                            id.name
                        ),
                    ));
                }
                let latest = self
                    .latest(&[module], cancel)?
                    .remove(module)
                    .and_then(Result::ok);
                let deferred = self.install(&path, cancel, progress)?;
                let after = self.probe(&dir, &id.name, &fresh)?;
                let after_version = after
                    .as_ref()
                    .filter(|b| b.path.as_deref() == Some(path.as_str()))
                    .and_then(|b| b.version.clone());
                // Moved, or was already at the latest release.
                let ok = after_version.as_deref().is_some_and(|now| {
                    now != version
                        || latest
                            .as_deref()
                            .is_some_and(|latest| newer(now, latest) == Some(false))
                });
                if !ok {
                    return Err(invalid(
                        ID,
                        format!("go install finished, but {} is still at {version}", id.name),
                    ));
                }
                deferred
            }
            _ => {
                // Only a Go program in the bin directory, exactly as listed.
                let before = before.ok_or_else(|| {
                    invalid(
                        ID,
                        format!("{} in {} is not a Go program", id.name, dir.display()),
                    )
                })?;
                if id.reference.is_some() && before.path != id.reference {
                    return Err(invalid(
                        ID,
                        format!("{} changed; refresh and retry", id.name),
                    ));
                }
                if cancel.requested() {
                    return Err(EngineError::Cancelled);
                }
                let file = dir.join(&id.name);
                progress(Progress::Message(format!("Removing {}…", file.display())));
                std::fs::remove_file(&file)
                    .map_err(|error| ExecutionError::Io(format!("{}: {error}", file.display())))?;
                false
            }
        };
        Ok(OperationOutcome {
            cancellation_deferred: deferred,
        })
    }
}

#[cfg(test)]
#[path = "go_bin_tests.rs"]
mod tests;
