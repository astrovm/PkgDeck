//! Flatpak apps and runtimes, user and system installations.
use super::*;
use crate::package::FLATPAK_NEW_REMOTE;

pub struct Flatpak<T = NativeTransport> {
    pub(super) transport: T,
    /// Remotes the last installed query could not ask about updates. The
    /// rest were asked, so their rows are complete.
    skipped: Vec<EngineError>,
    /// Set during an update check, which asks the remotes again. Other
    /// listings, such as Installed, use the summaries Flatpak already has.
    update_check: Option<u64>,
    /// Search also offers apps in the installation without their repository.
    offers_everywhere: bool,
}
/// A repository as `flatpak remotes` describes it.
#[derive(Debug, Eq, PartialEq)]
struct Remote {
    name: String,
    title: String,
    url: String,
    collection: String,
    /// Copying it elsewhere keeps what it promises: signed, over HTTPS, with
    /// nothing limiting what it offers. A filter or subset wouldn't survive
    /// the copy, and that copy would offer more than this one.
    copyable: bool,
}
impl Remote {
    /// One line of `flatpak remotes`. Flatpak prints `-` for an empty value
    /// and may leave off a last one.
    fn parse(line: &str, has_subset: bool) -> Option<Self> {
        let fields: Vec<&str> = line.split('\t').collect();
        let field = |index: usize| {
            fields
                .get(index)
                .map(|value| value.trim())
                .filter(|value| *value != "-")
                .unwrap_or_default()
        };
        let name = field(0);
        if !flatpak_id(name) {
            return None;
        }
        let (subset, options) = if has_subset {
            (field(5), field(6))
        } else {
            ("", field(5))
        };
        let limited = options
            .split(',')
            .any(|option| matches!(option.trim(), "disabled" | "no-gpg-verify" | "no-enumerate"));
        let url = field(2);
        Some(Self {
            name: name.to_owned(),
            title: field(1).to_owned(),
            url: url.to_owned(),
            collection: field(3).to_owned(),
            copyable: url.starts_with("https://")
                && field(4).is_empty()
                && subset.is_empty()
                && !limited,
        })
    }
    fn same_place(&self, other: &Self) -> bool {
        self.name == other.name || self.url.trim_end_matches('/') == other.url.trim_end_matches('/')
    }
    /// What Flatpak needs to add this repository and install one thing from
    /// it, in one command and so with one password prompt.
    fn flatpakref(&self, reference: (&str, &str), runtime: bool, keys: &[u8]) -> String {
        use base64::Engine as _;
        let (name, branch) = reference;
        // Lines are all that separates these values.
        let title: String = self
            .title
            .chars()
            .filter(|c| !c.is_control() && *c != '\\')
            .collect();
        let mut text = format!(
            "[Flatpak Ref]\nName={name}\nBranch={branch}\nTitle={title}\nUrl={}\nIsRuntime={runtime}\nGPGKey={}\nSuggestRemoteName={}\n",
            self.url,
            base64::engine::general_purpose::STANDARD.encode(keys),
            self.name,
        );
        if !self.collection.is_empty() {
            text.push_str(&format!("CollectionID={}\n", self.collection));
        }
        text
    }
}
fn flatpak_offer_reference(reference: &str) -> Option<(&str, &str, &str)> {
    let mut parts = reference.split('/');
    let (name, arch, branch) = (parts.next()?, parts.next()?, parts.next()?);
    (flatpak_id(name) && flatpak_id(arch) && flatpak_id(branch) && parts.next().is_none())
        .then_some((name, arch, branch))
}
impl<T: Transport> Flatpak<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            skipped: vec![],
            update_check: None,
            offers_everywhere: false,
        }
    }
}

pub(super) fn flatpak_id(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
pub(super) fn flatpak_reference(reference: &str) -> Option<(&str, &str, &str, &str)> {
    let mut parts = reference.split('/');
    let (kind, name, arch, branch) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    (matches!(kind, "app" | "runtime")
        && flatpak_id(name)
        && flatpak_id(arch)
        && flatpak_id(branch)
        && parts.next().is_none())
    .then_some((kind, name, arch, branch))
}
/// The patterns `flatpak mask` prints: one per line, indented by two
/// spaces. A header line, if any, is not indented.
pub(super) fn flatpak_masks(listing: &str) -> Vec<String> {
    listing
        .lines()
        .filter(|line| line.starts_with(' '))
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
        .map(str::to_owned)
        .collect()
}
/// If a mask pattern matches a full ref, as `flatpak update` decides.
///
/// This follows `flatpak_filter_glob_to_regexp` in flatpak's
/// `common/flatpak-utils.c`. A pattern is `[app/|runtime/]id[/arch[/branch]]`.
/// Without a kind it matches apps and runtimes. `*` matches any run of
/// `[.-_a-zA-Z0-9]`, so it never crosses a `/`. A part left out matches any
/// value, and an empty part before a `/` (as in `id//branch`) does too.
/// Flatpak ignores a pattern it can't read, so it matches nothing here.
pub(super) fn flatpak_masked(pattern: &str, reference: &str) -> bool {
    let Some((kind, id, arch, branch)) = flatpak_reference(reference) else {
        return false;
    };
    let glob = match pattern.split_once('/') {
        Some((prefix @ ("app" | "runtime"), rest)) => {
            if prefix != kind {
                return false;
            }
            rest
        }
        _ => pattern,
    };
    if glob.is_empty() {
        return false;
    }
    let parts: Vec<_> = glob.split('/').collect();
    if parts.len() > 3
        || !glob
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.*/".contains(&b))
    {
        return false;
    }
    let last = parts.len() - 1;
    parts
        .iter()
        .zip([id, arch, branch])
        .enumerate()
        .all(|(index, (part, value))| {
            // flatpak only widens an empty part when a `/` follows it.
            (part.is_empty() && index < last) || glob_matches(part.as_bytes(), value.as_bytes())
        })
}
/// A glob with `*` as its only wildcard, matched against the whole value.
fn glob_matches(glob: &[u8], value: &[u8]) -> bool {
    match glob.split_first() {
        None => value.is_empty(),
        Some((b'*', rest)) => (0..=value.len()).any(|skip| glob_matches(rest, &value[skip..])),
        Some((first, rest)) => value.first() == Some(first) && glob_matches(rest, &value[1..]),
    }
}
/// The ref an extension extends, from the `[ExtensionOf]` group that
/// `flatpak info --show-metadata` prints. `flatpak update` leaves an
/// extension alone while the ref it extends is masked.
pub(super) fn flatpak_extension_of(metadata: &str) -> Option<&str> {
    let mut group = "";
    for line in metadata.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            group = name;
        } else if group == "ExtensionOf" {
            if let Some(("ref", value)) = line.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
                return flatpak_reference(value).is_some().then_some(value);
            }
        }
    }
    None
}
/// The answer of a Flatpak query run on its own thread.
fn joined<R>(worker: std::thread::ScopedJoinHandle<'_, R>) -> R {
    worker.join().expect("Flatpak worker panicked")
}
// User and system installations are separate, and each `flatpak` read is
// its own process, so their queries run at once.
impl<T: Transport + Sync> Flatpak<T> {
    /// Where apps keep their data: `~/.var/app`, once the home is known.
    fn data_folders(&self) -> Option<app_data::DataFolders> {
        app_data::home(&self.transport).map(|home| app_data::DataFolders::flatpak(&home))
    }
    /// Every installed app by id, with its name, from every installation,
    /// including ones besides the user's and the system's.
    fn installed_apps(
        &self,
        cancel: &Cancellation,
    ) -> Result<std::collections::BTreeMap<String, String>, EngineError> {
        let output = self.read(
            &["list", "--app", "--columns=application,name"],
            cancel,
            false,
        )?;
        let text = String::from_utf8(output).map_err(|e| invalid("flatpak", e))?;
        Ok(text
            .lines()
            .filter_map(|line| {
                let (id, name) = line.split_once('\t').unwrap_or((line, ""));
                let name = if name.trim().is_empty() {
                    id
                } else {
                    name.trim()
                };
                flatpak_id(id).then(|| (id.to_owned(), name.to_owned()))
            })
            .collect())
    }
    pub(super) fn call(
        &self,
        args: &[&str],
        cancel: &Cancellation,
        write: bool,
        system: bool,
    ) -> Result<Completion, EngineError> {
        let result = self.transport.flatpak(
            &args.iter().map(OsString::from).collect::<Vec<_>>(),
            cancel,
            write,
            system,
        )?;
        if write {
            bytes("flatpak", result.clone())?;
        }
        Ok(result)
    }
    /// What a read-only command printed, once it succeeded.
    fn read(
        &self,
        args: &[&str],
        cancel: &Cancellation,
        system: bool,
    ) -> Result<Vec<u8>, EngineError> {
        bytes("flatpak", self.call(args, cancel, false, system)?)
    }
    /// What a search finds, and with `everywhere`, also what could be
    /// installed where its repository isn't set up yet.
    fn search_offers(
        &mut self,
        query: &str,
        everywhere: bool,
        cancel: &Cancellation,
    ) -> Result<Vec<Package>, EngineError> {
        if query.trim().is_empty() || query.starts_with('-') {
            return Err(invalid("flatpak", "expected a search term"));
        }
        self.skipped.clear();
        if flatpak_reference(query).is_some() {
            return self.installed(cancel).map(|packages| {
                packages
                    .into_iter()
                    .filter(|package| package.id.reference.as_deref() == Some(query))
                    .collect()
            });
        }
        // Local inventory is enough to choose Install versus Remove. Search
        // must not fetch remote update metadata just to establish this state.
        // Both catalogs and both inventories are read at once.
        let this = &*self;
        let (user, system, user_installed, system_installed) = std::thread::scope(|scope| {
            let system = scope.spawn(|| this.search_scope(query, cancel, true));
            let user_installed = scope.spawn(|| this.list(cancel, false, false, &mut vec![]));
            let system_installed = scope.spawn(|| this.list(cancel, true, false, &mut vec![]));
            let user = this.search_scope(query, cancel, false);
            (
                user,
                joined(system),
                joined(user_installed),
                joined(system_installed),
            )
        });
        // The user catalog is the primary source; a failing system query
        // (for example, a machine with no system remotes) must not fail
        // the whole search when user results are available.
        let mut result = user?;
        if let Ok(system) = system {
            result.extend(system);
        }
        // Offers in separate installations remain independently selectable.
        let mut seen = std::collections::BTreeSet::new();
        result.retain(|package| seen.insert(package.id.clone()));
        let mut installed = user_installed?;
        installed.extend(system_installed?);
        let elsewhere = if everywhere {
            self.offers_elsewhere(&result, &installed, cancel)
        } else {
            vec![]
        };
        let mut offers = Vec::new();
        for offer in result {
            let matches: Vec<_> =
                installed
                    .iter()
                    .filter(|package| {
                        package.id.scope == offer.id.scope
                            && package.id.reference.as_deref().and_then(|reference| {
                                reference.split_once('/').map(|(_, rest)| rest)
                            }) == offer.id.reference.as_deref()
                    })
                    .collect();
            if matches.is_empty() {
                offers.push(offer);
            } else {
                for package in matches {
                    let mut row = offer.clone();
                    row.id = package.id.clone();
                    row.installed_version = package.installed_version.clone();
                    offers.push(row);
                }
            }
        }
        offers.dedup_by(|a, b| a.id == b.id);
        offers.extend(elsewhere);
        Ok(offers)
    }
    /// An installation's repositories, disabled ones too.
    fn remotes(&self, cancel: &Cancellation, system: bool) -> Result<Vec<Remote>, EngineError> {
        let prefix = if system { "--system" } else { "--user" };
        let list = |columns: &str| {
            self.read(
                &[prefix, "remotes", "--show-disabled", columns],
                cancel,
                system,
            )
        };
        // Flatpak learned about subsets in 1.14. Any older one has none.
        let (output, has_subset) =
            match list("--columns=name,title,url,collection,filter,subset,options") {
                Ok(output) => (output, true),
                Err(_) => (
                    list("--columns=name,title,url,collection,filter,options")?,
                    false,
                ),
            };
        Ok(String::from_utf8_lossy(&output)
            .lines()
            .filter_map(|line| Remote::parse(line, has_subset))
            .collect())
    }
    /// Offers for the installation without a found app's repository, as long
    /// as that repository can be copied there safely.
    fn offers_elsewhere(
        &self,
        found: &[Package],
        installed: &[Package],
        cancel: &Cancellation,
    ) -> Vec<Package> {
        if found.is_empty() {
            return vec![];
        }
        let (Ok(user), Ok(system)) = (self.remotes(cancel, false), self.remotes(cancel, true))
        else {
            return vec![];
        };
        let copyable = |from: &[Remote], to: &[Remote], from_system: bool| {
            from.iter()
                .filter(|remote| {
                    remote.copyable
                        && !to.iter().any(|other| other.same_place(remote))
                        && self
                            .transport
                            .flatpak_remote_keys(from_system, &remote.name)
                            .is_some()
                })
                .map(|remote| remote.name.clone())
                .collect::<std::collections::BTreeSet<_>>()
        };
        let to_user = copyable(&system, &user, true);
        let to_system = if self.transport.system_flatpak_writable() {
            copyable(&user, &system, false)
        } else {
            Default::default()
        };
        let user_scope = Scope::User {
            uid: rustix::process::getuid().as_raw(),
        };
        found
            .iter()
            .filter_map(|offer| {
                let (copies, scope) = if offer.id.scope == Scope::System {
                    (&to_user, user_scope.clone())
                } else {
                    (&to_system, Scope::System)
                };
                let reference = offer.id.reference.as_deref()?;
                let there = installed.iter().any(|package| {
                    package.id.scope == scope
                        && package
                            .id
                            .reference
                            .as_deref()
                            .and_then(|installed| installed.split_once('/'))
                            .is_some_and(|(_, rest)| rest == reference)
                });
                (copies.contains(offer.id.remote.as_deref()?) && !there).then(|| {
                    let mut twin = offer.clone();
                    twin.id.scope = scope;
                    twin.id.reference = Some(format!("{FLATPAK_NEW_REMOTE}{reference}"));
                    twin
                })
            })
            .collect()
    }
    /// Installs what a `.flatpakref` describes.
    fn install_flatpakref(
        &self,
        bytes: &[u8],
        scope: &str,
        system: bool,
        cancel: &Cancellation,
    ) -> Result<Completion, EngineError> {
        let temporary = std::env::temp_dir().join(format!(
            "pkgdeck-flatpakref-{}-{}.flatpakref",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        self.install_flatpakref_at(&temporary, bytes, scope, system, cancel)
    }
    /// Installs from `bytes` written to `temporary`, a new file that is
    /// removed afterwards. A file already there is left alone.
    fn install_flatpakref_at(
        &self,
        temporary: &std::path::Path,
        bytes: &[u8],
        scope: &str,
        system: bool,
        cancel: &Cancellation,
    ) -> Result<Completion, EngineError> {
        use std::io::Write;
        let mut created = false;
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(temporary)
            .and_then(|mut file| {
                created = true;
                file.write_all(bytes)
            });
        let source = temporary.to_string_lossy().into_owned();
        let result = written
            .map_err(|error| invalid("flatpak", error))
            .and_then(|()| {
                self.call(
                    &[
                        scope,
                        "install",
                        "--noninteractive",
                        "--assumeyes",
                        "--reinstall",
                        "--from",
                        &source,
                    ],
                    cancel,
                    true,
                    system,
                )
            });
        if created {
            let _ = std::fs::remove_file(temporary);
        }
        result
    }
    /// Installs an app into the installation without its repository, adding
    /// that repository as the other installation has it. It's read again
    /// here: it may have changed since the search.
    fn install_with_new_remote(
        &self,
        id: &PackageId,
        reference: &str,
        cancel: &Cancellation,
    ) -> Result<Completion, EngineError> {
        let (name, arch, branch) = flatpak_offer_reference(reference)
            .filter(|(name, arch, _)| *name == id.name && *arch == id.architecture)
            .ok_or_else(|| invalid("flatpak", "invalid native ref"))?;
        let (system, scope) = match id.scope {
            Scope::System => (true, "--system"),
            Scope::User { uid } if uid == rustix::process::getuid().as_raw() => (false, "--user"),
            _ => return Err(invalid("flatpak", "invalid Flatpak scope")),
        };
        let remote_name = id
            .remote
            .as_deref()
            .filter(|remote| flatpak_id(remote))
            .ok_or_else(|| invalid("flatpak", "invalid remote"))?;
        let source_scope = if system { "--user" } else { "--system" };
        let unavailable = || {
            invalid(
                "flatpak",
                format!("the {remote_name} repository can't be added here anymore"),
            )
        };
        let remote = self
            .remotes(cancel, !system)?
            .into_iter()
            .find(|remote| remote.name == remote_name && remote.copyable)
            .ok_or_else(unavailable)?;
        let keys = self
            .transport
            .flatpak_remote_keys(!system, remote_name)
            .ok_or_else(unavailable)?;
        // Search results don't say whether they're apps or runtimes.
        let kind_is = |kind: &str| {
            let full = format!("{kind}/{name}/{arch}/{branch}");
            self.read(
                &[source_scope, "remote-info", remote_name, &full],
                cancel,
                !system,
            )
            .is_ok()
        };
        let runtime = !kind_is("app") && kind_is("runtime");
        let text = remote.flatpakref((name, branch), runtime, &keys);
        let result = self.install_flatpakref(text.as_bytes(), scope, system, cancel)?;
        // Without its catalog, the new repository's apps wouldn't show in
        // searches here. It's fetched as the user and failing changes nothing.
        let _ = self.call(
            &[
                scope,
                "update",
                "--appstream",
                "--noninteractive",
                remote_name,
            ],
            cancel,
            true,
            false,
        );
        Ok(result)
    }
    /// Remotes Flatpak made for one bundle or local build: disabled, or
    /// never listed. An unreadable list leaves none out.
    fn local_remotes(
        &self,
        prefix: &str,
        cancel: &Cancellation,
        system: bool,
    ) -> std::collections::BTreeSet<String> {
        let args = [
            prefix,
            "remotes",
            "--show-disabled",
            "--columns=name,options",
        ];
        let Ok(output) = self.call(&args, cancel, false, system) else {
            return Default::default();
        };
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .filter(|(_, options)| {
                options
                    .split(',')
                    .any(|option| matches!(option.trim(), "disabled" | "no-enumerate"))
            })
            .map(|(name, _)| name.trim().to_owned())
            .filter(|name| flatpak_id(name))
            .collect()
    }
    fn list(
        &self,
        cancel: &Cancellation,
        system: bool,
        updates: bool,
        skipped: &mut Vec<EngineError>,
    ) -> Result<Vec<Package>, EngineError> {
        let scope = if system {
            Scope::System
        } else {
            Scope::User {
                uid: rustix::process::getuid().as_raw(),
            }
        };
        let prefix = if system { "--system" } else { "--user" };
        let output = self.read(
            &[
                prefix,
                "list",
                "--columns=application,arch,branch,version,description,origin,options,name",
            ],
            cancel,
            system,
        )?;
        let text = String::from_utf8(output).map_err(|e| invalid("flatpak", e))?;
        let mut packages = Vec::new();
        let mut origins = Vec::new();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let fields: Vec<_> = line.split('\t').collect();
            if !(6..=8).contains(&fields.len())
                || !flatpak_id(fields[0])
                || !flatpak_id(fields[1])
                || !flatpak_id(fields[2])
                || (!fields[5].is_empty() && !flatpak_id(fields[5]))
            {
                return Err(invalid("flatpak", "invalid list metadata"));
            }
            let runtime = fields
                .get(6)
                .is_some_and(|options| options.split(',').any(|option| option.trim() == "runtime"));
            let kind = if runtime { "runtime" } else { "app" };
            let reference = format!("{kind}/{}/{}/{}", fields[0], fields[1], fields[2]);
            origins.push(fields[5].to_owned());
            packages.push(Package {
                id: PackageId {
                    backend: "flatpak".into(),
                    name: fields[0].into(),
                    architecture: fields[1].into(),
                    scope: scope.clone(),
                    remote: None,
                    reference: Some(reference),
                },
                display_name: fields
                    .get(7)
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or(&fields[0])
                    .trim()
                    .into(),
                summary: if runtime {
                    format!("Runtime {} ({})", fields[2], fields[4])
                } else {
                    fields[4].into()
                },
                installed_version: Some(fields[3].into()),
                candidate_version: Some(fields[3].into()),
                update: UpdateAvailability::Current,
                icon: None,
                component_ids: vec![],
                homepages: vec![],
                adopt_with: None,
                waiting_until: None,
            });
        }
        if packages.is_empty() || !updates {
            return Ok(packages);
        }
        // `remote-ls` reads versions from the AppStream data Flatpak keeps,
        // which it refreshes about once a day. An update check fetches it
        // first, or a new build shows the version of an older one. A failure
        // only leaves the labels as they were.
        if self.update_check.is_some() && !cancel.requested() {
            let _ = self.call(
                &[prefix, "update", "--appstream", "--noninteractive"],
                cancel,
                false,
                system,
            );
        }
        // Flatpak compares commits, not version labels: rebuilds and runtimes
        // can have an update even when the version is unchanged or empty.
        let remote_updates = |remote: Option<&str>| -> Result<String, EngineError> {
            let ask = |cached: bool| -> Result<String, EngineError> {
                let mut args = vec![
                    prefix,
                    "remote-ls",
                    "--updates",
                    "--columns=ref,version,origin",
                ];
                if cached {
                    args.push("--cached");
                }
                args.extend(remote);
                let output = self.read(&args, cancel, system)?;
                String::from_utf8(output).map_err(|e| invalid("flatpak", e))
            };
            // Outside an update check, use the summaries Flatpak already has.
            // A remote it never fetched has none, so that one is asked.
            match self.update_check {
                None => ask(true).or_else(|_| ask(false)),
                Some(_) => ask(false),
            }
        };
        let mut remotes: std::collections::BTreeSet<_> = origins
            .iter()
            .filter(|origin| !origin.is_empty())
            .map(String::as_str)
            .collect();
        let mut texts = Vec::new();
        let first = remote_updates(None);
        // A bundle or a local build installs from a remote of its own that
        // Flatpak disables or never lists. Nothing can be asked there, and
        // flatpak refuses to list any remote while one is.
        let local = if first.is_err() && !cancel.requested() {
            self.local_remotes(prefix, cancel, system)
        } else {
            Default::default()
        };
        let installed_from = remotes.len();
        remotes.retain(|remote| !local.contains(*remote));
        match first {
            Ok(text) => texts.push(text),
            // Nothing left to ask: what's installed came from bundles or
            // local builds only.
            Err(_) if remotes.is_empty() && installed_from > 0 && !cancel.requested() => {}
            // One unreachable remote makes flatpak refuse to list any. Ask
            // each remote on its own so the others still show their updates.
            Err(first)
                if !cancel.requested() && (remotes.len() > 1 || remotes.len() < installed_from) =>
            {
                let remote_updates = &remote_updates;
                let answers: Vec<_> = std::thread::scope(|scope| {
                    let workers: Vec<_> = remotes
                        .into_iter()
                        .map(|remote| scope.spawn(move || remote_updates(Some(remote))))
                        .collect();
                    workers.into_iter().map(joined).collect()
                });
                let mut failures = Vec::new();
                for answer in answers {
                    match answer {
                        Ok(text) => texts.push(text),
                        Err(error) => failures.push(error),
                    }
                }
                if texts.is_empty() || cancel.requested() {
                    return Err(first);
                }
                skipped.extend(failures);
            }
            Err(error) => return Err(error),
        }
        let mut found = Vec::new();
        for line in texts
            .iter()
            .flat_map(|text| text.lines())
            .filter(|line| !line.trim().is_empty())
        {
            let fields: Vec<_> = line.split('\t').collect();
            let [reference, version, origin] = fields.as_slice() else {
                return Err(invalid("flatpak", "invalid update metadata"));
            };
            if flatpak_reference(reference).is_none() || !flatpak_id(origin) {
                return Err(invalid("flatpak", "invalid update metadata"));
            }
            found.push((*reference, *version, *origin));
        }
        // `remote-ls --updates` still lists a masked ref, but `flatpak
        // update` leaves it alone, like the packages pacman.conf ignores.
        let masks = if found.is_empty() || cancel.requested() {
            vec![]
        } else {
            self.masks(prefix, cancel, system)
        };
        let masked = |reference: &str| masks.iter().any(|mask| flatpak_masked(mask, reference));
        for (reference, version, origin) in found {
            if masked(reference)
                || (!masks.is_empty()
                    && reference.starts_with("runtime/")
                    && self
                        .extension_of(prefix, reference, cancel, system)
                        .is_some_and(|parent| masked(&parent)))
            {
                continue;
            }
            for (package, installed_from) in packages.iter_mut().zip(&origins) {
                if package.id.reference.as_deref() == Some(reference) && installed_from == origin {
                    package.candidate_version = Some(version.into());
                    package.update = UpdateAvailability::Available;
                }
            }
        }
        Ok(packages)
    }
    /// What `flatpak mask` holds back in one installation. An unreadable
    /// list holds back nothing.
    fn masks(&self, prefix: &str, cancel: &Cancellation, system: bool) -> Vec<String> {
        self.read(&[prefix, "mask"], cancel, system)
            .map(|output| flatpak_masks(&String::from_utf8_lossy(&output)))
            .unwrap_or_default()
    }
    /// The ref an installed extension extends, if its metadata names one.
    fn extension_of(
        &self,
        prefix: &str,
        reference: &str,
        cancel: &Cancellation,
        system: bool,
    ) -> Option<String> {
        let output = self
            .read(
                &[prefix, "info", "--show-metadata", reference],
                cancel,
                system,
            )
            .ok()?;
        flatpak_extension_of(&String::from_utf8_lossy(&output)).map(str::to_owned)
    }
    fn search_scope(
        &self,
        query: &str,
        cancel: &Cancellation,
        system: bool,
    ) -> Result<Vec<Package>, EngineError> {
        let scope = if system {
            Scope::System
        } else {
            Scope::User {
                uid: rustix::process::getuid().as_raw(),
            }
        };
        let prefix = if system { "--system" } else { "--user" };
        let output = self.read(
            &[
                prefix,
                "search",
                "--columns=name,description,application,version,branch,remotes",
                query,
            ],
            cancel,
            system,
        )?;
        let output = String::from_utf8(output).map_err(|e| invalid("flatpak", e))?;
        // Without matches flatpak prints a translated notice such as
        // "No matches found" instead of rows. Every real row has tabs.
        if !output.contains('\t') {
            return Ok(vec![]);
        }
        output
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                let fields: Vec<_> = line.split('\t').collect();
                let remote = fields
                    .get(5)
                    .and_then(|value| value.split(',').next())
                    .filter(|value| flatpak_id(value));
                if fields.len() != 6
                    || !flatpak_id(fields[2])
                    || !flatpak_id(fields[4])
                    || remote.is_none()
                {
                    return Err(invalid("flatpak", "invalid remote search metadata"));
                }
                Ok(Package {
                    id: PackageId {
                        backend: "flatpak".into(),
                        name: fields[2].into(),
                        architecture: std::env::consts::ARCH.into(),
                        scope: scope.clone(),
                        remote: remote.map(str::to_owned),
                        reference: Some(format!(
                            "{}/{}/{}",
                            fields[2],
                            std::env::consts::ARCH,
                            fields[4]
                        )),
                    },
                    display_name: fields[0].into(),
                    summary: fields[1].into(),
                    installed_version: None,
                    candidate_version: Some(fields[3].into()),
                    update: UpdateAvailability::Unknown,
                    icon: None,
                    component_ids: vec![],
                    homepages: vec![],
                    adopt_with: None,
                    waiting_until: None,
                })
            })
            .collect()
    }
    fn target(&self, id: &PackageId) -> Result<(bool, &'static str), EngineError> {
        if id.backend != "flatpak" || !flatpak_id(&id.name) || !flatpak_id(&id.architecture) {
            return Err(invalid("flatpak", "foreign or invalid Flatpak identity"));
        }
        if let Some(reference) = &id.reference {
            let (name, arch, _) = flatpak_reference(reference)
                .map(|(_, name, arch, branch)| (name, arch, branch))
                .or_else(|| flatpak_offer_reference(reference))
                .ok_or_else(|| invalid("flatpak", "invalid native ref"))?;
            if name != id.name || arch != id.architecture {
                return Err(invalid(
                    "flatpak",
                    "native ref does not match package identity",
                ));
            }
        }
        match id.scope {
            Scope::System => Ok((true, "--system")),
            Scope::User { .. } => Ok((false, "--user")),
            _ => Err(invalid(
                "flatpak",
                "Flatpak packages must be user or system scoped",
            )),
        }
    }
}
impl<T: Transport + Sync> Backend for Flatpak<T> {
    fn id(&self) -> &str {
        "flatpak"
    }
    /// Flatpak ids are reverse-DNS names with at least one dot, and refs
    /// contain slashes, so a plain name such as `cowsay` never matches.
    fn may_have(&self, name: &str) -> bool {
        (name.contains('.') || name.contains('/'))
            && name
                .split('/')
                .all(|part| part.is_empty() || flatpak_id(part))
    }
    fn capabilities(&self) -> &[Capability] {
        // Leftover app data can always be cleaned, unused runtimes only
        // where Flatpak can preview them.
        CLEAN_CAPABILITIES
    }
    fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
        match self.call(
            &["--user", "remotes", "--columns=name"],
            cancel,
            false,
            false,
        ) {
            Ok(_) => Ok(Availability::Available),
            Err(EngineError::Execution(ExecutionError::Disabled(reason))) => {
                Ok(Availability::Unavailable(reason))
            }
            Err(e) => Err(e),
        }
    }
    fn query_errors(&self) -> Vec<EngineError> {
        self.skipped.clone()
    }
    fn arm_update_check(&mut self, token: Option<u64>) {
        self.update_check = token;
    }
    fn offer_everywhere(&mut self) {
        self.offers_everywhere = true;
    }
    /// An exact name is about what's already set up.
    fn lookup(&mut self, name: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        self.search_offers(name, false, cancel)
    }
    fn search(&mut self, query: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        self.search_offers(query, self.offers_everywhere, cancel)
    }
    fn installed(&mut self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        let home = self.transport.env("HOME").map(PathBuf::from);
        let this = &*self;
        let (user, system) = std::thread::scope(|scope| {
            let system = scope.spawn(|| {
                let mut skipped = Vec::new();
                this.list(cancel, true, true, &mut skipped)
                    .map(|packages| (packages, skipped))
            });
            let mut skipped = Vec::new();
            let user = this
                .list(cancel, false, true, &mut skipped)
                .map(|packages| (packages, skipped));
            (user, joined(system))
        });
        let (mut result, mut skipped) = user?;
        let (system, system_skipped) = system?;
        result.extend(system);
        skipped.extend(system_skipped);
        self.skipped = skipped;
        for package in &mut result {
            // Exported icons double as the installed check per scope; `list`
            // only reports user and system installations.
            let root = if package.id.scope == Scope::System {
                Some(PathBuf::from("/var/lib/flatpak/exports"))
            } else {
                home.as_ref()
                    .map(|home| home.join(".local/share/flatpak/exports"))
            };
            if let Some(root) = root {
                package.icon = flatpak_icon(&[root], &package.id.name);
            }
            // The Flatpak application id is itself the AppStream component id.
            if package
                .id
                .reference
                .as_deref()
                .is_some_and(|reference| reference.starts_with("app/"))
            {
                package.component_ids = vec![package.id.name.clone()];
            }
        }
        Ok(result)
    }
    fn details(
        &mut self,
        id: &PackageId,
        cancel: &Cancellation,
    ) -> Result<PackageDetails, EngineError> {
        if id.remote.is_some() {
            return self
                .search(id.name.as_str(), cancel)?
                .into_iter()
                .find(|package| package.id == *id)
                .map(|package| PackageDetails {
                    description: package.summary.clone(),
                    homepage: None,
                    dependencies: vec![],
                    package,
                    data: None,
                })
                .ok_or(EngineError::NotFound);
        }
        let package = self
            .installed(cancel)?
            .into_iter()
            .find(|p| p.id == *id)
            .ok_or(EngineError::NotFound)?;
        // Runtimes keep no data of their own.
        let runtime = package
            .id
            .reference
            .as_deref()
            .is_some_and(|reference| reference.starts_with("runtime/"));
        let data = (!runtime)
            .then(|| self.data_folders())
            .flatten()
            .and_then(|folders| folders.data(&id.name, cancel));
        Ok(PackageDetails {
            description: package.summary.clone(),
            homepage: None,
            dependencies: vec![],
            package,
            data,
        })
    }
    fn cleanup(&mut self, cancel: &Cancellation) -> Result<Vec<CleanupItem>, EngineError> {
        let mut items = if self.transport.supports_flatpak_cleanup() {
            self.cleanup_unused(cancel)?
        } else {
            vec![]
        };
        if let Some(folders) = self.data_folders() {
            items.extend(folders.leftovers(&self.installed_apps(cancel)?, cancel)?);
        }
        Ok(items)
    }
    fn cleanup_plan(
        &mut self,
        id: &CleanupId,
        cancel: &Cancellation,
    ) -> Result<CleanupItem, EngineError> {
        if id.backend != "flatpak" {
            return Err(EngineError::NotFound);
        }
        if app_data::is_data_key(&id.key) {
            let folders = self.data_folders().ok_or(EngineError::NotFound)?;
            return folders.plan(&id.key, &self.installed_apps(cancel)?, cancel);
        }
        self.cleanup(cancel)?
            .into_iter()
            .find(|item| item.id == *id)
            .ok_or(EngineError::NotFound)
    }
    fn execute(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        if let Operation::Install(id) = operation {
            if id
                .reference
                .as_deref()
                .is_some_and(|value| value.starts_with("artifact:flatpak:"))
            {
                // The scope is checked before the bundle is fetched.
                let (system, scope) = match id.scope {
                    Scope::System => (true, "--system"),
                    Scope::User { uid } if uid == rustix::process::getuid().as_raw() => {
                        (false, "--user")
                    }
                    _ => return Err(invalid("flatpak", "invalid Flatpak scope")),
                };
                let staged = crate::artifact::stage(id, cancel)?
                    .expect("artifact references always stage a file or fail");
                progress(Progress::Message(format!(
                    "Installing Flatpak bundle {}…",
                    id.name
                )));
                // A bundle replaces an installed copy, newer or not, so its
                // page can offer Update, Reinstall or Downgrade.
                let result = self.call(
                    &[
                        scope,
                        "install",
                        "--noninteractive",
                        "--assumeyes",
                        "--reinstall",
                        "--bundle",
                        &staged.path().to_string_lossy(),
                    ],
                    cancel,
                    true,
                    system,
                )?;
                return Ok(OperationOutcome {
                    cancellation_deferred: result.cancellation_deferred,
                });
            }
            if let Some(bytes) = crate::flatpak_ref::verified_source(id, cancel)? {
                // Verification accepts only system and current-user scopes.
                let (system, scope) = if id.scope == Scope::System {
                    (true, "--system")
                } else {
                    (false, "--user")
                };
                progress(Progress::Message(format!(
                    "Installing Flatpak reference for {}…",
                    id.name
                )));
                let result = self.install_flatpakref(&bytes, scope, system, cancel)?;
                return Ok(OperationOutcome {
                    cancellation_deferred: result.cancellation_deferred,
                });
            }
            if let Some(reference) = id
                .reference
                .as_deref()
                .and_then(|value| value.strip_prefix(FLATPAK_NEW_REMOTE))
            {
                progress(Progress::Message(format!(
                    "Adding a repository and installing {}…",
                    id.name
                )));
                let result = self.install_with_new_remote(id, reference, cancel)?;
                return Ok(OperationOutcome {
                    cancellation_deferred: result.cancellation_deferred,
                });
            }
        }
        if let Operation::Clean(id) = operation {
            if app_data::is_data_key(&id.key) {
                let folders = self.data_folders().ok_or(EngineError::NotFound)?;
                let installed = self.installed_apps(cancel)?;
                return folders.trash(
                    &id.key,
                    &installed,
                    app_data::trash(&self.transport),
                    cancel,
                    progress,
                );
            }
            if !self.transport.supports_flatpak_cleanup() {
                return Err(self.unsupported(Capability::Clean));
            }
            return self.clean_unused(id, cancel);
        }
        let (id, verb) = match operation {
            Operation::Refresh { backend } if backend == "flatpak" => {
                // Appstream metadata only: no app is downloaded or changed. The
                // system scope runs as the user because this is not privileged.
                let (user, system) = std::thread::scope(|scope| {
                    let system = scope.spawn(|| {
                        self.call(
                            &["--system", "update", "--appstream", "--noninteractive"],
                            cancel,
                            true,
                            false,
                        )
                    });
                    let user = self.call(
                        &["--user", "update", "--appstream", "--noninteractive"],
                        cancel,
                        true,
                        false,
                    );
                    (user, system.join().expect("flatpak refresh panicked"))
                });
                user?;
                system?;
                return Ok(OperationOutcome::default());
            }
            Operation::Install(id) => (id, "install"),
            Operation::Remove(id) => (id, "uninstall"),
            Operation::Upgrade(id) => (id, "update"),
            Operation::UpgradeAll { backend } if backend == "flatpak" => {
                // Stop at the first failed installation so a privileged system
                // write never runs after a user update fails.
                for (system, scope) in [(false, "--user"), (true, "--system")] {
                    self.call(
                        &[scope, "update", "--noninteractive", "--assumeyes"],
                        cancel,
                        true,
                        system,
                    )?;
                }
                progress(Progress::Message("Updated Flatpak packages.".into()));
                return Ok(OperationOutcome::default());
            }
            _ => return Err(invalid("flatpak", "foreign operation")),
        };
        let (system, scope) = self.target(id)?;
        progress(Progress::Message(format!(
            "Running Flatpak {verb} for {}…",
            id.name
        )));
        let reference = id.reference.as_deref().unwrap_or(&id.name);
        let mut args = vec![scope, verb, "--noninteractive", "--assumeyes"];
        if reference.starts_with("runtime/") {
            args.push("--runtime");
        } else if reference.starts_with("app/") || id.reference.is_none() {
            args.push("--app");
        }
        // Search metadata does not identify app versus runtime. Preserve its
        // name/architecture/branch and let Flatpak resolve the kind.
        if verb == "install" {
            args.push(id.remote.as_deref().unwrap_or("flathub"));
        }
        args.push(reference);
        let result = self.call(&args, cancel, true, system)?;
        Ok(OperationOutcome {
            cancellation_deferred: result.cancellation_deferred,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Answers every Flatpak call with success and records its arguments.
    #[derive(Clone, Default)]
    struct Calls(Arc<Mutex<Vec<Vec<String>>>>);
    impl Transport for Calls {
        fn flatpak(
            &self,
            args: &[OsString],
            _: &Cancellation,
            _: bool,
            _: bool,
        ) -> Result<Completion, ExecutionError> {
            let args = args.iter().map(|arg| arg.to_string_lossy().into());
            self.0.lock().unwrap().push(args.collect());
            Ok(Completion {
                code: Some(0),
                signal: None,
                stdout: vec![],
                stderr: vec![],
                truncated: false,
                cancellation_deferred: false,
            })
        }
    }
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pkgdeck-flatpak-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_flatpakref_is_installed_from_a_file_removed_afterwards() {
        let dir = scratch("ref");
        let file = dir.join("app.flatpakref");
        let calls = Calls::default();
        Flatpak::new(calls.clone())
            .install_flatpakref_at(
                &file,
                b"[Flatpak Ref]\n",
                "--user",
                false,
                &Cancellation::default(),
            )
            .unwrap();
        let path = file.to_string_lossy().into_owned();
        assert_eq!(
            *calls.0.lock().unwrap(),
            [[
                "--user",
                "install",
                "--noninteractive",
                "--assumeyes",
                "--reinstall",
                "--from",
                path.as_str()
            ]]
        );
        assert!(!file.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_flatpakref_file_that_cannot_be_made_is_an_error_and_nothing_runs() {
        let dir = scratch("taken");
        // Someone else's file at that path stays.
        let taken = dir.join("app.flatpakref");
        std::fs::write(&taken, "theirs").unwrap();
        // A folder that isn't there can't hold one.
        let missing = dir.join("missing/app.flatpakref");
        let calls = Calls::default();
        let flatpak = Flatpak::new(calls.clone());
        for file in [&taken, &missing] {
            let error = flatpak
                .install_flatpakref_at(file, b"", "--user", false, &Cancellation::default())
                .unwrap_err();
            assert!(matches!(error, EngineError::InvalidResponse { .. }));
        }
        assert!(calls.0.lock().unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(&taken).unwrap(), "theirs");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_ref_that_is_not_a_flatpak_ref_is_refused_before_running() {
        let calls = Calls::default();
        let id = PackageId {
            backend: "flatpak".into(),
            name: "org.example.App".into(),
            architecture: "x86_64".into(),
            scope: Scope::System,
            remote: None,
            reference: Some("not a ref".into()),
        };
        let error = Flatpak::new(calls.clone())
            .execute(
                &Operation::Remove(id),
                &Cancellation::default(),
                &mut drop::<Progress>,
            )
            .unwrap_err();
        assert!(error.to_string().contains("invalid native ref"));
        assert!(calls.0.lock().unwrap().is_empty());
    }

    #[test]
    fn only_flatpak_refresh_and_upgrade_requests_run_flatpak() {
        let calls = Calls::default();
        let mut backend = Flatpak::new(calls.clone());
        let cancel = Cancellation::default();
        let operations = |source: &str| {
            [
                Operation::Refresh {
                    backend: source.into(),
                },
                Operation::UpgradeAll {
                    backend: source.into(),
                },
            ]
        };
        for operation in operations("apt") {
            assert!(matches!(
                backend.execute(&operation, &cancel, &mut drop::<Progress>),
                Err(EngineError::InvalidResponse { .. })
            ));
        }
        assert!(calls.0.lock().expect("command log").is_empty());
        for operation in operations("flatpak") {
            backend
                .execute(&operation, &cancel, &mut drop::<Progress>)
                .expect("run Flatpak operation");
        }
        let mut logged = calls.0.lock().expect("command log").clone();
        // Refresh runs user and system scopes concurrently; UpgradeAll stays ordered.
        logged[0..2].sort();
        assert_eq!(
            logged,
            [
                ["--system", "update", "--appstream", "--noninteractive"],
                ["--user", "update", "--appstream", "--noninteractive"],
                ["--user", "update", "--noninteractive", "--assumeyes"],
                ["--system", "update", "--noninteractive", "--assumeyes"],
            ]
        );
    }

    #[test]
    fn every_part_of_an_offer_reference_is_checked() {
        assert_eq!(
            flatpak_offer_reference("org.example.App/x86_64/stable"),
            Some(("org.example.App", "x86_64", "stable"))
        );
        for reference in [
            "-bad/x86_64/stable",
            "org.example.App/-bad/stable",
            "org.example.App/x86_64/-bad",
            "org.example.App/x86_64/stable/extra",
            "org.example.App/x86_64",
        ] {
            assert_eq!(flatpak_offer_reference(reference), None, "{reference}");
        }
    }

    #[test]
    fn an_identity_with_a_bad_architecture_is_refused() {
        let backend = Flatpak::new(Calls::default());
        let id = |name: &str, architecture: &str| PackageId {
            backend: "flatpak".into(),
            name: name.into(),
            architecture: architecture.into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        };
        assert!(backend.target(&id("org.example.App", "x86_64")).is_ok());
        for (name, architecture) in [("-bad", "x86_64"), ("org.example.App", "-bad")] {
            assert!(
                backend.target(&id(name, architecture)).is_err(),
                "{name} {architecture}"
            );
        }
    }

    #[test]
    fn installs_name_their_remote_and_apps_say_they_are_apps() {
        let calls = Calls::default();
        let mut backend = Flatpak::new(calls.clone());
        let cancel = Cancellation::default();
        let id = PackageId {
            backend: "flatpak".into(),
            name: "org.example.App".into(),
            architecture: "x86_64".into(),
            scope: Scope::System,
            remote: Some("beta".into()),
            reference: Some("app/org.example.App/x86_64/stable".into()),
        };
        for operation in [Operation::Install(id.clone()), Operation::Remove(id)] {
            backend
                .execute(&operation, &cancel, &mut drop::<Progress>)
                .unwrap();
        }
        let reference = "app/org.example.App/x86_64/stable";
        assert_eq!(
            *calls.0.lock().unwrap(),
            [
                vec![
                    "--system",
                    "install",
                    "--noninteractive",
                    "--assumeyes",
                    "--app",
                    "beta",
                    reference
                ],
                vec![
                    "--system",
                    "uninstall",
                    "--noninteractive",
                    "--assumeyes",
                    "--app",
                    reference
                ],
            ]
        );
    }

    /// One installed user app, in a home where its icon is exported.
    struct Listed(PathBuf);
    impl Transport for Listed {
        fn flatpak(
            &self,
            args: &[OsString],
            _: &Cancellation,
            _: bool,
            _: bool,
        ) -> Result<Completion, ExecutionError> {
            let list = args.first().is_some_and(|arg| arg == "--user")
                && args.get(1).is_some_and(|arg| arg == "list");
            Ok(Completion {
                code: Some(0),
                signal: None,
                stdout: if list {
                    b"org.pkgdeck.IconTest\tx86_64\tstable\t1.0\tA test\tflathub\t\tIcon test\n"
                        .to_vec()
                } else {
                    vec![]
                },
                stderr: vec![],
                truncated: false,
                cancellation_deferred: false,
            })
        }
        fn env(&self, name: &str) -> Option<OsString> {
            (name == "HOME").then(|| self.0.clone().into_os_string())
        }
    }

    #[test]
    fn a_user_app_shows_the_icon_its_own_installation_exports() {
        let home = scratch("home-icon");
        let apps = home.join(".local/share/flatpak/exports/share/icons/hicolor/64x64/apps");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(apps.join("org.pkgdeck.IconTest.png"), "png").unwrap();
        let mut backend = Flatpak::new(Listed(home.clone()));
        let packages = backend.installed(&Cancellation::default()).unwrap();
        assert_eq!(packages.len(), 1);
        assert_eq!(
            packages[0].icon,
            Some(apps.join("org.pkgdeck.IconTest.png"))
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    /// Answers a search with these rows.
    struct Searched(&'static [u8]);
    impl Transport for Searched {
        fn flatpak(
            &self,
            _: &[OsString],
            _: &Cancellation,
            _: bool,
            _: bool,
        ) -> Result<Completion, ExecutionError> {
            Ok(Completion {
                code: Some(0),
                signal: None,
                stdout: self.0.to_vec(),
                stderr: vec![],
                truncated: false,
                cancellation_deferred: false,
            })
        }
    }

    #[test]
    fn a_search_row_with_more_columns_than_asked_is_refused() {
        let cancel = Cancellation::default();
        let found = Flatpak::new(Searched(
            b"App\tDoes things\torg.example.App\t1.0\tstable\tflathub\n",
        ))
        .search_scope("app", &cancel, true)
        .unwrap();
        assert_eq!(found.len(), 1);
        assert!(Flatpak::new(Searched(
            b"App\tDoes things\torg.example.App\t1.0\tstable\tflathub\textra\n",
        ))
        .search_scope("app", &cancel, true)
        .is_err());
        // A branch that could leave the reference is refused, even with a
        // good remote.
        assert!(Flatpak::new(Searched(
            b"App\tDoes things\torg.example.App\t1.0\tstable/x\tflathub\n",
        ))
        .search_scope("app", &cancel, true)
        .is_err());
    }
}
