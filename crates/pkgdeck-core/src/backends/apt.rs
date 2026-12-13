//! APT: Debian and Ubuntu packages, read with apt-cache and changed through the host runner.
use super::*;

pub struct Apt<T = NativeTransport> {
    pub transport: T,
    pub(super) desktop_entries: Option<std::collections::BTreeMap<String, PathBuf>>,
    pub(super) components: Option<std::collections::BTreeMap<String, Vec<String>>>,
    /// What the last exact lookup read, in full. The details that follow it
    /// (`pkd info`) come from here instead of a second helper run. Read
    /// once; changes clear it.
    looked_up: Vec<PackageDetails>,
    /// Set during an update check, which refreshes the lists first.
    update_check: Option<u64>,
    upgrade_check_error: Option<EngineError>,
    /// Once a write is prepared, its preview and execution use the same lists.
    use_system_lists: bool,
}
impl<T> Apt<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            desktop_entries: None,
            components: None,
            looked_up: vec![],
            update_check: None,
            upgrade_check_error: None,
            use_system_lists: false,
        }
    }
}

/// APT may omit the architecture suffix for the native architecture, or for
/// an architecture-independent package. The candidate itself always names it.
fn planned_upgrade(line: &str) -> Option<(&str, &str, &str, &str)> {
    let (name, versions) = line.strip_prefix("Inst ")?.split_once(" [")?;
    let (installed, candidate) = versions.split_once("] (")?;
    let (version, rest) = candidate.split_once(' ')?;
    let (before_end, _) = rest.split_once("])")?;
    let (_, arch) = before_end.rsplit_once('[')?;
    Some((name, arch, installed, version))
}

impl AptUpgradePlan {
    pub fn has_downgrades(&self) -> bool {
        apt_summary(&self.preview)
            .and_then(|summary| apt_count(summary, "downgraded"))
            .is_some_and(|count| count > 0)
    }

    pub fn check_no_downgrades(&self) -> Result<(), EngineError> {
        if self.has_downgrades() {
            return Err(EngineError::Refused {
                backend: "apt".into(),
                refusal: Refusal::Explained("APT would downgrade installed packages.".into()),
            });
        }
        Ok(())
    }

    pub fn upgrade_changes(&self) -> impl Iterator<Item = PlannedChange> + '_ {
        self.preview
            .lines()
            .filter_map(planned_upgrade)
            .map(|(name, _, installed, version)| PlannedChange {
                action: PlannedAction::Upgrade,
                name: name.into(),
                installed_version: Some(installed.into()),
                candidate_version: Some(version.into()),
            })
    }
}

fn apt_summary(preview: &str) -> Option<&str> {
    preview.lines().find(|line| {
        line.contains(" upgraded, ")
            && line.contains(" newly installed, ")
            && line.contains(" to remove")
    })
}

fn apt_count(summary: &str, action: &str) -> Option<usize> {
    summary.split(',').find_map(|part| {
        let (count, label) = part.trim().split_once(' ')?;
        if label.starts_with(action) {
            count.parse().ok()
        } else {
            None
        }
    })
}

pub(super) fn parse_apt_upgrade_plan(output: &[u8]) -> Result<AptUpgradePlan, EngineError> {
    let preview = std::str::from_utf8(output)
        .map_err(|e| invalid("apt", e))?
        .trim();
    let summary = apt_summary(preview)
        .ok_or_else(|| invalid("apt", "simulation did not include a transaction summary"))?;
    let (Some(upgrades), Some(installs), Some(removals)) = (
        apt_count(summary, "upgraded"),
        apt_count(summary, "newly installed"),
        apt_count(summary, "to remove"),
    ) else {
        return Err(invalid("apt", "invalid simulation counts"));
    };
    let replacements = upgrades
        .checked_add(apt_count(summary, "reinstalled").unwrap_or(0))
        .and_then(|count| count.checked_add(apt_count(summary, "downgraded").unwrap_or(0)))
        .ok_or_else(|| invalid("apt", "invalid simulation counts"))?;
    let mut plan = AptUpgradePlan {
        preview: preview.into(),
        upgrades: Vec::new(),
        installs: Vec::new(),
        removals: Vec::new(),
    };
    for line in preview.lines() {
        let mut fields = line.split_whitespace();
        match fields.next() {
            Some("Inst") => {
                let name = fields
                    .next()
                    .ok_or_else(|| invalid("apt", "incomplete install action"))?;
                let existing = fields.next().is_some_and(|field| field.starts_with('['));
                if existing {
                    plan.upgrades.push(name.into());
                } else {
                    plan.installs.push(name.into());
                }
            }
            Some("Remv" | "Purg") => {
                let name = fields
                    .next()
                    .ok_or_else(|| invalid("apt", "incomplete removal action"))?;
                plan.removals.push(name.into());
            }
            _ => {}
        }
    }
    if plan.upgrades.len() != replacements
        || plan.installs.len() != installs
        || plan.removals.len() != removals
    {
        return Err(invalid(
            "apt",
            "simulation actions did not match its summary",
        ));
    }
    Ok(plan)
}
pub(super) fn parse_apt_transaction_plan(
    operation: &Operation,
    output: &[u8],
) -> Result<TransactionPlan, EngineError> {
    let parsed = parse_apt_upgrade_plan(output)?;
    parsed.check_no_downgrades()?;
    let mut changes = Vec::new();
    for line in parsed.preview.lines() {
        let mut fields = line.split_whitespace();
        let kind = fields.next();
        let Some(name) = fields.next() else { continue };
        let action = match kind {
            Some("Inst") if parsed.upgrades.iter().any(|item| item == name) => {
                PlannedAction::Upgrade
            }
            Some("Inst") => PlannedAction::Install,
            Some("Remv" | "Purg") => PlannedAction::Remove,
            _ => continue,
        };
        let tokens: Vec<_> = fields.collect();
        let installed_version = tokens
            .iter()
            .find(|field| field.starts_with('['))
            .map(|field| field.trim_matches(['[', ']']).to_owned());
        let candidate_version = if matches!(action, PlannedAction::Remove) {
            None
        } else {
            tokens
                .iter()
                .find(|field| field.starts_with('('))
                .map(|field| {
                    field
                        .trim_start_matches('(')
                        .trim_end_matches(')')
                        .to_owned()
                })
        };
        changes.push(PlannedChange {
            action,
            name: name.into(),
            installed_version,
            candidate_version,
        });
    }
    Ok(TransactionPlan {
        operation: operation.clone(),
        native_preview: parsed.preview,
        changes,
        download_bytes: None,
        disk_bytes: None,
        restart_required: None,
        adopts: None,
    })
}

impl<T: Transport> Apt<T> {
    fn verify_upgrade_candidates(
        &mut self,
        packages: &mut [PackageDetails],
        cancel: &Cancellation,
    ) -> Result<(), EngineError> {
        self.upgrade_check_error = None;
        let candidates = packages
            .iter_mut()
            .map(|details| &mut details.package)
            .filter(|package| package.update == UpdateAvailability::Available);
        let mut candidates = candidates.peekable();
        if candidates.peek().is_none() {
            return Ok(());
        }
        let plan = match self.simulated_upgrade(cancel) {
            Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
            result => result,
        };
        let upgrades = plan.as_ref().map_err(Clone::clone).and_then(|plan| {
            let upgrades: std::collections::BTreeSet<_> = plan
                .preview
                .lines()
                .filter_map(planned_upgrade)
                .map(|(name, arch, _, version)| {
                    (
                        name.split_once(':').map_or(name, |(name, _)| name),
                        arch,
                        version,
                    )
                })
                .collect();
            if upgrades.len() != plan.upgrades.len() {
                return Err(invalid(
                    "apt",
                    "could not read the planned upgrade versions",
                ));
            }
            Ok(upgrades)
        });
        match upgrades {
            Ok(upgrades) => {
                for package in candidates {
                    let planned = package.candidate_version.as_deref().is_some_and(|version| {
                        upgrades.contains(&(
                            package.id.name.as_str(),
                            package.id.architecture.as_str(),
                            version,
                        ))
                    });
                    if !planned {
                        package.update = UpdateAvailability::KeptBack;
                    }
                }
            }
            Err(error) => {
                self.upgrade_check_error = Some(error);
                for package in candidates {
                    package.update = UpdateAvailability::Unknown;
                }
            }
        }
        Ok(())
    }
    fn check_named_upgrades(
        &mut self,
        ids: &[&PackageId],
        cancel: &Cancellation,
    ) -> Result<(), EngineError> {
        self.use_system_lists = true;
        let mut found = self.query("installed", "", "", cancel)?;
        found.retain(|details| ids.contains(&&details.package.id));
        self.verify_upgrade_candidates(&mut found, cancel)?;
        if let Some(error) = self.upgrade_check_error.take() {
            return Err(error);
        }
        for details in found {
            let package = details.package;
            if package.update == UpdateAvailability::KeptBack
                || (package.update == UpdateAvailability::Current
                    && package.candidate_version.is_some()
                    && package.candidate_version != package.installed_version)
            {
                return Err(EngineError::Refused {
                    backend: "apt".into(),
                    refusal: Refusal::Explained(format!("APT kept back {}.", package.id.name)),
                });
            }
        }
        Ok(())
    }
    fn simulated_operation(
        &self,
        operation: &Operation,
        cancel: &Cancellation,
    ) -> Result<Option<TransactionPlan>, EngineError> {
        let (verb, id) = match operation {
            Operation::Install(id) | Operation::Upgrade(id) => ("install", id),
            Operation::Remove(id) => ("remove", id),
            _ => return Ok(None),
        };
        let artifact = if matches!(operation, Operation::Install(_)) {
            crate::artifact::stage(id, cancel)?
        } else {
            None
        };
        let target = if let Some(staged) = artifact.as_ref() {
            staged.path().display().to_string()
        } else if matches!(operation, Operation::Install(_)) {
            crate::local_deb::verified_path(id, cancel)?
                .map_or_else(|| self.target(id), |path| Ok(path.display().to_string()))?
        } else {
            self.target(id)?
        };
        let mut args = self.simulate_args();
        args.extend([OsString::from(verb), OsString::from(target)]);
        let output = bytes(
            "apt",
            self.transport
                .system_manager("apt-get", &args, cancel, false)?,
        )?;
        parse_apt_transaction_plan(operation, &output).map(Some)
    }
    fn simulated_upgrade(&self, cancel: &Cancellation) -> Result<AptUpgradePlan, EngineError> {
        let mut args = self.simulate_args();
        args.push("dist-upgrade".into());
        let output = bytes(
            "apt",
            self.transport
                .system_manager("apt-get", &args, cancel, false)?,
        )?;
        parse_apt_upgrade_plan(&output)
    }
    fn installed_metadata(&mut self, packages: Vec<PackageDetails>) -> Vec<Package> {
        let home = self.transport.env("HOME").map(PathBuf::from);
        packages
            .into_iter()
            .map(|mut d| {
                if let Some(desktop) = self.desktop_entries().get(&d.package.id.name).cloned() {
                    d.package.icon = desktop_icon(home.as_deref(), &desktop);
                }
                d.package.component_ids = self
                    .component_map()
                    .get(&d.package.id.name)
                    .cloned()
                    .unwrap_or_default();
                // The native helper already reports the control-file
                // homepage for every package: reuse it as a grouping key
                // so CLI tools (no AppStream entry) group across managers.
                d.package.homepages = d.homepage.into_iter().collect();
                d.package
            })
            .collect()
    }
    /// A dry run reads a check's own copy of the lists while it's newer,
    /// like every other APT query. The change itself refreshes the
    /// system's lists first (see `prepare`).
    fn simulate_args(&self) -> Vec<OsString> {
        let mut args = ["--simulate", "-o", "Debug::NoLocking=1"]
            .map(OsString::from)
            .to_vec();
        if let Some(dir) = (!self.use_system_lists)
            .then(|| self.transport.private_index("apt"))
            .flatten()
        {
            args.push("-o".into());
            args.push(format!("Dir::State::Lists={}", dir.join("lists").display()).into());
        }
        args
    }
    fn query(
        &self,
        mode: &str,
        query: &str,
        arch: &str,
        cancel: &Cancellation,
    ) -> Result<Vec<PackageDetails>, EngineError> {
        let result = if self.use_system_lists {
            self.transport.apt_query_system(mode, query, arch, cancel)
        } else {
            self.transport.apt_query(mode, query, arch, cancel)
        }?;
        serde_json::from_slice(&bytes("apt", result)?).map_err(|e| invalid("apt", e))
    }
    fn target(&self, id: &PackageId) -> Result<String, EngineError> {
        if id.backend != "apt" || id.scope != Scope::System {
            return Err(invalid("apt", "foreign identity or scope"));
        }
        let target = format!("{}:{}", id.name, id.architecture);
        AptAction::Install(target.clone()).arguments()?;
        Ok(target)
    }
    /// Installed packages mapped to their desktop entries, scanned once per
    /// backend lifetime. Backend instances are rebuilt for every load, so the
    /// cache never outlives the query that populated it; repeated selections
    /// reuse it instead of re-reading every dpkg file list.
    fn desktop_entries(&mut self) -> &std::collections::BTreeMap<String, PathBuf> {
        self.desktop_entries
            .get_or_insert_with(|| apt_desktop_map(std::path::Path::new("/var/lib/dpkg/info")))
    }
    /// Installed packages mapped to their AppStream component-id stems,
    /// scanned once per backend lifetime like the desktop entries above.
    fn component_map(&mut self) -> &std::collections::BTreeMap<String, Vec<String>> {
        self.components.get_or_insert_with(|| {
            dep11_component_ids(std::path::Path::new("/var/lib/app-info/yaml"))
        })
    }
}
impl<T: Transport> Backend for Apt<T> {
    fn id(&self) -> &str {
        "apt"
    }
    fn has_update_index(&self) -> bool {
        true
    }
    fn arm_update_check(&mut self, token: Option<u64>) {
        self.update_check = token;
        if token.is_some() {
            self.use_system_lists = false;
        }
    }
    fn refresh_update_index(&mut self, cancel: &Cancellation) -> Result<(), EngineError> {
        if self.update_check.is_none() || self.refresh_without_password(cancel)? {
            return Ok(());
        }
        // Without PackageKit, the check fills its own copy of the lists.
        let Some(copy) = self.transport.prepare_private_index("apt", cancel)? else {
            return Ok(());
        };
        self.looked_up.clear();
        let args = crate::private_index::apt_refresh_args(&copy.dir);
        bytes(
            "apt",
            self.transport.refresh_index("apt-get", &args, cancel)?,
        )
        .map(|_| ())
    }
    fn refresh_without_password(&mut self, cancel: &Cancellation) -> Result<bool, EngineError> {
        let refreshed = self.transport.packagekit_refresh("apt", cancel)?;
        if refreshed {
            self.looked_up.clear();
        }
        Ok(refreshed)
    }
    fn capabilities(&self) -> &[Capability] {
        CLEAN_CAPABILITIES
    }
    fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
        availability(self.transport.apt_query("detect", "", "", cancel))
    }
    fn search(&mut self, query: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        let mut found = self.query("search", query, "", cancel)?;
        self.verify_upgrade_candidates(&mut found, cancel)?;
        Ok(found
            .into_iter()
            .map(|mut d| {
                let home = self.transport.env("HOME").map(PathBuf::from);
                if let Some(desktop) = self.desktop_entries().get(&d.package.id.name).cloned() {
                    d.package.icon = desktop_icon(home.as_deref(), &desktop);
                }
                d.package
            })
            .collect())
    }
    /// Every architecture of one exact name, with the full details search
    /// rows leave out, kept for the details call that usually follows.
    fn lookup(&mut self, name: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        self.upgrade_check_error = None;
        self.looked_up.clear();
        // A name APT can't have is never sent to it.
        if name.contains(':') || AptAction::Install(name.into()).arguments().is_err() {
            return Ok(vec![]);
        }
        let mut found = self.query("lookup", name, "", cancel)?;
        self.verify_upgrade_candidates(&mut found, cancel)?;
        // Exact identity and details remain readable when update verification fails.
        self.upgrade_check_error = None;
        let home = self.transport.env("HOME").map(PathBuf::from);
        let packages = found
            .iter()
            .map(|d| {
                let mut package = d.package.clone();
                if let Some(desktop) = self.desktop_entries().get(&package.id.name).cloned() {
                    package.icon = desktop_icon(home.as_deref(), &desktop);
                }
                package
            })
            .collect();
        self.looked_up = found;
        Ok(packages)
    }
    fn installed(&mut self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        let mut packages = self.query("installed", "", "", cancel)?;
        self.verify_upgrade_candidates(&mut packages, cancel)?;
        Ok(self.installed_metadata(packages))
    }
    fn installed_for_removal(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Vec<Package>, EngineError> {
        self.upgrade_check_error = None;
        let packages = self.query("installed", "", "", cancel)?;
        Ok(self.installed_metadata(packages))
    }
    fn query_errors(&self) -> Vec<EngineError> {
        self.upgrade_check_error.iter().cloned().collect()
    }
    fn details(
        &mut self,
        id: &PackageId,
        cancel: &Cancellation,
    ) -> Result<PackageDetails, EngineError> {
        self.target(id)?;
        let looked_up = std::mem::take(&mut self.looked_up)
            .into_iter()
            .find(|d| d.package.id == *id);
        let mut details = match looked_up {
            Some(details) => details,
            None => self
                .query("details", &id.name, &id.architecture, cancel)?
                .into_iter()
                .find(|d| d.package.id == *id)
                .ok_or(EngineError::NotFound)?,
        };
        if details.package.installed_version.is_some() {
            let home = self.transport.env("HOME").map(PathBuf::from);
            if let Some(desktop) = self.desktop_entries().get(&id.name).cloned() {
                details.package.icon = desktop_icon(home.as_deref(), &desktop);
            }
            details.package.component_ids = self
                .component_map()
                .get(&id.name)
                .cloned()
                .unwrap_or_default();
            details.package.homepages = details.homepage.clone().into_iter().collect();
        }
        Ok(details)
    }
    fn cleanup(&mut self, cancel: &Cancellation) -> Result<Vec<CleanupItem>, EngineError> {
        let report = self.cleanup_report(cancel);
        if let Some(failure) = report.failures.into_iter().next() {
            Err(failure.error)
        } else {
            Ok(report.items)
        }
    }
    fn cleanup_report(&mut self, cancel: &Cancellation) -> CleanupReport {
        self.cleanup_apt_report(cancel)
    }
    fn cleanup_plan(
        &mut self,
        id: &CleanupId,
        cancel: &Cancellation,
    ) -> Result<CleanupItem, EngineError> {
        if id.backend != "apt" {
            return Err(invalid("apt", "foreign cleanup task"));
        }
        self.cleanup_apt_task(&id.key, cancel)?
            .ok_or(EngineError::NotFound)
    }
    fn apt_upgrade_plan(&mut self, cancel: &Cancellation) -> Result<AptUpgradePlan, EngineError> {
        self.simulated_upgrade(cancel)
    }
    fn prepare(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<(), EngineError> {
        if !matches!(
            operation,
            Operation::UpgradeAll { .. } | Operation::Upgrade(_)
        ) {
            return Ok(());
        }
        self.looked_up.clear();
        progress(Progress::Message("Refreshing package lists…".into()));
        self.transport.apt_write(AptAction::Refresh, cancel)?;
        self.use_system_lists = true;
        Ok(())
    }
    fn operation_plan(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
    ) -> Result<Option<TransactionPlan>, EngineError> {
        self.simulated_operation(operation, cancel)
    }
    fn execute(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        // A change can make what a lookup read out of date.
        self.looked_up.clear();
        let staged_artifact = match operation {
            Operation::Install(id) => crate::artifact::stage(id, cancel)?,
            _ => None,
        };
        let staged = match operation {
            Operation::Install(id) => crate::local_deb::stage(id, cancel)?,
            _ => None,
        };
        let action = match operation {
            Operation::Refresh { backend } if backend == "apt" => AptAction::Refresh,
            Operation::Install(id) => {
                if let Some(archive) = staged_artifact.as_ref() {
                    AptAction::InstallLocal(archive.path().to_owned())
                } else if let Some(archive) = staged.as_ref() {
                    AptAction::InstallLocal(archive.path().to_owned())
                } else {
                    AptAction::Install(self.target(id)?)
                }
            }
            Operation::Remove(id) => AptAction::Remove(self.target(id)?),
            Operation::Upgrade(id) => {
                let target = self.target(id)?;
                self.check_named_upgrades(&[id], cancel)?;
                AptAction::Upgrade(target)
            }
            Operation::UpgradeAll { backend } if backend == "apt" => AptAction::UpgradeAll,
            Operation::Clean(id) if id.backend == "apt" && id.key == "autoremove" => {
                AptAction::Autoremove
            }
            Operation::Clean(id) if id.backend == "apt" && id.key == "clean" => AptAction::Clean,
            _ => return Err(invalid("apt", "foreign operation")),
        };
        progress(Progress::Message(
            "Running apt-get. If you cancel, PkgDeck waits for APT to finish.".into(),
        ));
        let result = self.transport.apt_write(action, cancel)?;
        if matches!(operation, Operation::Refresh { .. }) {
            self.use_system_lists = true;
        }
        Ok(OperationOutcome {
            cancellation_deferred: result.cancellation_deferred,
        })
    }
    fn execute_group(
        &mut self,
        operations: &[Operation],
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Option<Result<Vec<OperationOutcome>, EngineError>> {
        if operations.len() < 2 {
            return None;
        }
        self.looked_up.clear();
        let grouped = (|| {
            let actions = operations
                .iter()
                .map(|operation| match operation {
                    Operation::Install(id) => Ok(AptAction::Install(self.target(id)?)),
                    Operation::Remove(id) => Ok(AptAction::Remove(self.target(id)?)),
                    Operation::Upgrade(id) => Ok(AptAction::Upgrade(self.target(id)?)),
                    _ => Err(invalid("apt", "mixed APT batch")),
                })
                .collect::<Result<Vec<_>, EngineError>>()?;
            AptAction::group_arguments(&actions)?;
            let upgrades: Vec<_> = operations
                .iter()
                .filter_map(|operation| match operation {
                    Operation::Upgrade(id) => Some(id),
                    _ => None,
                })
                .collect();
            if !upgrades.is_empty() {
                self.check_named_upgrades(&upgrades, cancel)?;
            }
            progress(Progress::Message(format!(
                "Updating {} APT packages in one transaction…",
                actions.len()
            )));
            let result = self.transport.apt_write_group(&actions, cancel)?;
            Ok(vec![
                OperationOutcome {
                    cancellation_deferred: result.cancellation_deferred
                };
                actions.len()
            ])
        })();
        Some(grouped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers every APT lookup with one installed package.
    struct Installed(Vec<u8>);
    impl Transport for Installed {
        fn apt_query(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &Cancellation,
        ) -> Result<Completion, ExecutionError> {
            Ok(Completion {
                code: Some(0),
                signal: None,
                stdout: self.0.clone(),
                stderr: vec![],
                truncated: false,
                cancellation_deferred: false,
            })
        }
    }

    #[test]
    fn simulation_counts_too_large_to_add_are_invalid() {
        let error = parse_apt_upgrade_plan(
            b"18446744073709551615 upgraded, 1 reinstalled, 0 newly installed, 0 to remove and 0 not upgraded.\n",
        )
        .unwrap_err();
        assert!(error.to_string().contains("invalid simulation counts"));
    }

    #[test]
    fn a_removal_without_a_package_name_is_invalid() {
        let error = parse_apt_upgrade_plan(
            b"0 upgraded, 0 newly installed, 1 to remove and 0 not upgraded.\nRemv\n",
        )
        .unwrap_err();
        assert!(error.to_string().contains("incomplete removal action"));
    }

    const UPGRADE: &str = "Inst tool [1.0] (2.0 Synthetic [amd64])\n";

    #[test]
    fn only_a_plan_that_downgrades_something_has_downgrades() {
        for (summary, downgrades) in [
            (
                "1 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.",
                false,
            ),
            // A count of none is no downgrade.
            (
                "1 upgraded, 0 newly installed, 0 downgraded, 0 to remove and 0 not upgraded.",
                false,
            ),
            (
                "0 upgraded, 0 newly installed, 1 downgraded, 0 to remove and 0 not upgraded.",
                true,
            ),
        ] {
            let plan = parse_apt_upgrade_plan(format!("{summary}\n{UPGRADE}").as_bytes())
                .expect("a plan whose actions match its summary");
            assert_eq!(plan.has_downgrades(), downgrades, "{summary}");
            assert_eq!(plan.check_no_downgrades().is_err(), downgrades, "{summary}");
        }
    }

    #[test]
    fn a_plan_lists_each_upgrade_with_both_versions_and_nothing_else() {
        let plan = parse_apt_upgrade_plan(
            concat!(
                "2 upgraded, 1 newly installed, 1 to remove and 0 not upgraded.\n",
                "Inst tool [1.0] (2.0 Synthetic [amd64])\n",
                "Inst library:arm64 [3.1-1] (3.2-1 Synthetic [arm64])\n",
                "Inst helper (0.5 Synthetic [all])\n",
                "Remv retired [1.0]\n",
            )
            .as_bytes(),
        )
        .expect("a plan whose actions match its summary");
        let upgrade = |name: &str, installed: &str, candidate: &str| PlannedChange {
            action: PlannedAction::Upgrade,
            name: name.into(),
            installed_version: Some(installed.into()),
            candidate_version: Some(candidate.into()),
        };
        assert_eq!(
            plan.upgrade_changes().collect::<Vec<_>>(),
            [
                upgrade("tool", "1.0", "2.0"),
                upgrade("library:arm64", "3.1-1", "3.2-1"),
            ]
        );
    }

    #[test]
    fn each_kind_of_action_must_match_its_own_count() {
        let install = "Inst helper (0.5 Synthetic [all])\n";
        let removal = "Remv retired [1.0]\n";
        for (summary, actions) in [
            // One upgrade promised, none listed.
            ("1 upgraded, 0 newly installed, 0 to remove", ""),
            // One install promised, none listed.
            ("0 upgraded, 1 newly installed, 0 to remove", ""),
            // One removal promised, none listed.
            ("0 upgraded, 0 newly installed, 1 to remove", ""),
            // An upgrade listed in place of the promised install.
            ("0 upgraded, 1 newly installed, 0 to remove", UPGRADE),
            ("1 upgraded, 0 newly installed, 0 to remove", install),
            ("1 upgraded, 0 newly installed, 0 to remove", removal),
        ] {
            let error = parse_apt_upgrade_plan(
                format!("{summary} and 0 not upgraded.\n{actions}").as_bytes(),
            )
            .expect_err("actions that do not match the summary");
            assert!(
                error.to_string().contains("did not match its summary"),
                "{summary} with {actions:?}: {error}"
            );
        }
    }

    #[test]
    fn only_a_line_with_all_three_counts_is_the_summary() {
        // These lines each name two of the three counts.
        for advisory in [
            "1 package was not upgraded, use 'apt autoremove' to remove old ones.",
            "1 package was newly installed, use 'apt autoremove' to remove old ones.",
            "1 upgraded, 0 newly installed, see the log.",
        ] {
            let plan = parse_apt_upgrade_plan(
                format!(
                    "{advisory}\n1 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.\n{UPGRADE}"
                )
                .as_bytes(),
            )
            .map(|plan| plan.upgrades)
            .map_err(|error| error.to_string());
            assert_eq!(plan, Ok(vec!["tool".to_string()]), "{advisory}");
        }
    }

    #[test]
    fn disarming_the_update_check_keeps_the_lists_in_use() {
        let mut apt = Apt::new(Installed(vec![]));
        apt.use_system_lists = true;
        apt.arm_update_check(None);
        assert!(apt.use_system_lists);
        assert_eq!(apt.update_check, None);
        apt.arm_update_check(Some(3));
        assert!(!apt.use_system_lists);
    }

    #[test]
    fn installed_packages_without_a_desktop_entry_have_no_icon() {
        let id = PackageId {
            backend: "apt".into(),
            name: "pkgdeck-fixture-tool".into(),
            architecture: "amd64".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        };
        let details = PackageDetails {
            package: Package {
                id: id.clone(),
                display_name: "pkgdeck-fixture-tool".into(),
                summary: "Fixture".into(),
                installed_version: Some("1.0".into()),
                candidate_version: Some("1.0".into()),
                update: UpdateAvailability::Current,
                icon: None,
                component_ids: vec![],
                homepages: vec![],
                adopt_with: None,
                waiting_until: None,
            },
            description: "Fixture".into(),
            homepage: Some("https://example.invalid/tool".into()),
            dependencies: vec![],
            data: None,
        };
        let mut apt = Apt::new(Installed(serde_json::to_vec(&[details]).unwrap()));
        apt.desktop_entries = Some(Default::default());
        apt.components = Some(Default::default());
        let found = apt.details(&id, &Cancellation::default()).unwrap();
        assert_eq!(found.package.icon, None);
        assert_eq!(found.package.homepages, ["https://example.invalid/tool"]);
    }

    #[test]
    fn details_after_lookup_use_the_requested_architecture() {
        let found = ["amd64", "arm64"].map(|architecture| PackageDetails {
            package: Package {
                id: PackageId {
                    backend: "apt".into(),
                    name: "pkgdeck-fixture-tool".into(),
                    architecture: architecture.into(),
                    scope: Scope::System,
                    remote: None,
                    reference: None,
                },
                display_name: "Fixture tool".into(),
                summary: "Fixture package".into(),
                installed_version: None,
                candidate_version: Some("1.0".into()),
                update: UpdateAvailability::Unknown,
                icon: None,
                component_ids: vec![],
                homepages: vec![],
                adopt_with: None,
                waiting_until: None,
            },
            description: format!("Fixture details for {architecture}"),
            homepage: None,
            dependencies: vec![],
            data: None,
        });
        let reply = serde_json::to_vec(&found).expect("encode both package records");
        let mut apt = Apt::new(Installed(reply));
        apt.desktop_entries = Some(Default::default());
        apt.components = Some(Default::default());
        let cancel = Cancellation::default();
        let offered = apt
            .lookup("pkgdeck-fixture-tool", &cancel)
            .expect("look up both architectures");
        assert_eq!(offered.len(), 2);
        let requested = &offered[1].id;
        let detail = apt.details(requested, &cancel).expect("read exact details");
        assert_eq!(detail.package.id, *requested);
        assert_eq!(detail.description, "Fixture details for arm64");
    }
}
