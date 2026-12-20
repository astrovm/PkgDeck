use super::*;

// Only a complete answer can show that a held update is gone.
fn checked_sources(report: &PackageReport) -> impl Iterator<Item = &str> {
    report
        .successful_sources
        .iter()
        .map(String::as_str)
        .filter(|source| !report.failures.iter().any(|f| f.backend == *source))
}

impl Controller {
    /// Where the login item goes, for tests of the window.
    #[doc(hidden)]
    pub fn use_autostart_path(&mut self, path: PathBuf) {
        self.autostart_path = Some(path);
    }

    pub fn set_autostart(&mut self, enabled: bool) -> bool {
        let result = self
            .autostart_path
            .clone()
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "No user configuration directory",
                )
            })
            .and_then(|path| pkgdeck_core::background::set_autostart(&path, enabled));
        match result {
            Ok(()) => true,
            Err(error) => {
                self.set_status(format!(
                    "Autostart couldn't be changed: {}",
                    sentence_tail(&plain_text(&error.to_string(), None))
                ));
                false
            }
        }
    }
    pub fn check_updates(
        &mut self,
        sources: &str,
        enabled: bool,
        offline: bool,
        metered: bool,
        force: bool,
    ) {
        let now = epoch_seconds();
        let busy =
            self.worker.is_some() || !self.confirmed_queue.is_empty() || self.pending.is_some();
        // Updates waiting for power, a build or Cua Driver to go idle: check
        // again as soon as that's over, instead of a whole interval later.
        let retry = self.auto_update
            && !busy
            && ((self.auto_held.is_some() && self.still_held().is_none())
                || (self.driver_in_use && self.driver_is_idle()));
        if !self
            .background_schedule
            .ready(now, enabled, offline, metered, busy, force || retry)
        {
            // Cleaning is due once a day, whatever the checks find. Tied to
            // checks alone, an automatic update or a build at check time
            // would put it off again and again.
            if enabled && !busy {
                self.schedule_auto_clean();
            }
            return;
        }
        let sources: Vec<String> = sources
            .split(',')
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
        // An empty engine can finish the check and schedule daily cleanup.
        if sources != [pkgdeck_core::backends::NO_BACKENDS]
            && sources
                .iter()
                .any(|id| !pkgdeck_core::backends::BACKEND_IDS.contains(&id.as_str()))
        {
            return;
        }
        self.background = true;
        self.start(Job::BackgroundUpdates(sources));
    }
    /// Discard even a reply that reached the window before the user
    /// changed sources. The next scheduled poll can check the new set.
    pub fn invalidate_background_check(&mut self) {
        if let Some(Worker {
            job: Job::BackgroundUpdates(_),
            cancel,
            ..
        }) = &self.worker
        {
            cancel.cancel();
            self.background_schedule.retry();
        }
    }
    pub fn set_auto_update(&mut self, enabled: bool) {
        self.auto_update = enabled;
        if !enabled {
            self.auto_held = None;
            self.driver_in_use = false;
        }
    }
    pub fn auto_update(&self) -> bool {
        self.auto_update
    }
    /// Discard preloads outside a load or worker completion. A stale preload
    /// cannot clear busy when it finishes. A running worker still owns that
    /// transition, including when another request is queued behind it.
    pub(super) fn discard_preloads(&mut self) {
        let preload_only = self.awaiting_prefetch && self.worker.is_none();
        self.invalidate_prefetch();
        if preload_only {
            self.set_busy(false);
        }
    }
    /// Lists kept from earlier say what was waiting under the old choice for
    /// Wait for new releases. They still show at once, and reload behind.
    pub fn forget_update_list(&mut self) {
        self.view_cache.expire();
        self.discard_preloads();
        self.engine = None;
        self.engine_scope = None;
    }
    /// Leave these sources' updates for you, even with automatic updates.
    pub fn set_manual_sources(&mut self, sources: Vec<String>) {
        self.manual_sources = sources;
    }
    pub fn manual_sources(&self) -> &[String] {
        &self.manual_sources
    }
    /// Whether automatic updates wait for the charger and for a connection
    /// that isn't metered. Cleaning waits for the charger too.
    /// Where Flatpak links install by default: for the whole system, or for
    /// this user.
    pub fn set_opened_flatpaks_for_system(&mut self, system: bool) {
        self.opened_flatpaks_for_system = system;
    }
    pub fn opened_flatpaks_for_system(&self) -> bool {
        self.opened_flatpaks_for_system
    }
    pub fn set_waits(&mut self, battery: bool, metered: bool) {
        self.waits = Waits { battery, metered };
    }
    pub fn waits(&self) -> Waits {
        self.waits
    }
    /// Takes the updates an automatic run finished off the count, which
    /// otherwise stays until the next check, hours away.
    pub(super) fn forget_finished_updates(&mut self, operations: &[Operation], ran: &Batch) {
        let finished: Vec<&Operation> = operations
            .iter()
            .zip(ran.outcomes())
            .filter(|(_, outcome)| *outcome == Outcome::Finished)
            .map(|(operation, _)| operation)
            .collect();
        let updates = std::mem::take(&mut self.auto_run_updates);
        let done = updates
            .iter()
            .filter(|id| finished.iter().any(|o| covers_update(o, id)))
            .count() as u64;
        if done == 0 {
            return;
        }
        let mut state: Value = serde_json::from_str(self.background_state()).unwrap_or_default();
        let available = state["available"].as_u64().unwrap_or(0);
        state["available"] = json!(available.saturating_sub(done));
        state["notify"] = json!(false);
        self.set_background_state(encoded(state));
    }
    /// Whether Cua Driver is idle now, going by what its processes did since
    /// the last time this asked.
    pub(super) fn driver_is_idle(&mut self) -> bool {
        let natives = self.natives;
        let work = (natives.driver_work)(&(natives.host)());
        let now = epoch_seconds();
        self.driver_idle.update(work, now)
    }
    /// Why automatic updates wait now, if they still do. A new reason
    /// replaces the old one in the background state.
    pub(super) fn still_held(&mut self) -> Option<Hold> {
        let natives = self.natives;
        let hold = (natives.hold)(&(natives.host)(), self.waits);
        if hold.is_some() && hold != self.auto_held {
            self.auto_held = hold;
            let mut state: Value =
                serde_json::from_str(self.background_state()).unwrap_or_default();
            state["waiting"] = json!(hold.map(Hold::key));
            state["waiting_for"] = json!(self.held_for_builds());
            state["notify"] = json!(false);
            self.set_background_state(encoded(state));
        }
        hold
    }
    /// Carry over when the copy that ran before last checked, so this one
    /// waits out the interval instead of checking right away.
    pub fn resume_checks(&mut self, last_check: u64) {
        self.background_schedule.resume(last_check);
    }
    /// Whether a window shows the sections. Without one, nothing preloads
    /// and what was preloaded goes, so PkgDeck stays small in the tray.
    pub fn set_window_open(&mut self, open: bool) {
        if self.window_open == open {
            return;
        }
        self.window_open = open;
        if !open {
            self.resume_preload = self.awaiting_prefetch;
        }
        self.discard_preloads();
        if open {
            // Show what was kept at once, while the sections load again.
            if self.view_cache.entries.is_empty() {
                let kept = self.view_store.as_ref().map(ViewStore::cached);
                for (key, view) in kept.into_iter().flatten() {
                    self.view_cache.insert(key, view);
                }
            }
            if self.resume_preload {
                self.load_active_section();
            }
        } else {
            self.prefetch.clear();
            self.view_cache.entries.clear();
            self.prepared_rows = RowsCache::default();
            self.invalidate_details();
            if self.worker.is_none() {
                self.engine = None;
                self.engine_scope = None;
            }
        }
        self.sync_needs_poll();
    }
    /// Clean automatically, and when that last happened, so a restart
    /// doesn't clean again the same day.
    pub fn set_auto_clean(&mut self, enabled: bool, cleaned_at: u64) {
        self.auto_clean = enabled;
        self.auto_cleaned_at = cleaned_at;
    }
    pub fn auto_clean(&self) -> bool {
        self.auto_clean
    }
    pub fn set_auto_clean_worktrees(&mut self, enabled: bool) {
        self.auto_clean_worktrees = enabled;
    }
    pub fn set_cleanup_preferences(&mut self, preferences: &str) {
        if let Ok(preferences) = serde_json::from_str(preferences) {
            self.cleanup_preferences = preferences;
        }
    }
    pub fn auto_clean_worktrees(&self) -> bool {
        self.auto_clean_worktrees
    }
    /// Clean when it's been a day, nothing else is waiting to run, and the
    /// computer is plugged in and not building: after a check that started
    /// no update, or between checks.
    pub(super) fn schedule_auto_clean(&mut self) {
        const DAY: u64 = 24 * 60 * 60;
        let now = epoch_seconds();
        if (!self.auto_clean && !self.auto_clean_worktrees)
            || now < self.auto_cleaned_at.saturating_add(DAY)
            || self.pending.is_some()
            || self.queued.is_some()
            || self.validated_confirmed.is_some()
            || !self.confirmed_queue.is_empty()
        {
            return;
        }
        // Cleaning downloads nothing, so a metered connection doesn't count.
        // A build holds only the tasks that remove what it uses: they wait
        // for it on their own.
        let natives = self.natives;
        let waits = Waits {
            metered: false,
            ..self.waits
        };
        if !matches!(
            (natives.hold)(&(natives.host)(), waits),
            None | Some(Hold::Build)
        ) {
            return;
        }
        let job = Job::AutoClean {
            caches: self.auto_clean,
            worktrees: self.auto_clean_worktrees,
            preferences: self.cleanup_preferences.clone(),
        };
        self.validated_confirmed = Some(Confirmed {
            job,
            activity_id: None,
            cleanup_preview: vec![],
        });
        self.sync_needs_poll();
    }
    /// Remember the cleanup tasks of `job` that wait for a build, as they
    /// were reviewed, to try them again until it's over. `activity` is the
    /// Activity run they belong to.
    pub(super) fn wait_for_builds(
        &mut self,
        job: &Job,
        ended: &[(Outcome, Option<String>)],
        activity: Option<u64>,
    ) {
        let waiting: Vec<WaitingClean> = job
            .operations()
            .iter()
            .zip(ended)
            .enumerate()
            .filter(|(_, (_, (outcome, _)))| *outcome == Outcome::Waiting)
            .filter_map(|(index, (operation, _))| {
                let item = self
                    .cleanup
                    .iter()
                    .find(|item| matches!(operation, Operation::Clean(id) if item.id == *id))?;
                Some(WaitingClean {
                    item: item.clone(),
                    activity: activity
                        .map(|activity| (activity, index))
                        .into_iter()
                        .collect(),
                })
            })
            .collect();
        self.keep_waiting(waiting);
    }
    /// Show what automatic cleaning ran in Activity, and keep the tasks
    /// that wait for a build waiting.
    pub(super) fn record_auto_clean(
        &mut self,
        tasks: Vec<(CleanupItem, Outcome, Option<String>)>,
        started_at: u64,
    ) {
        if tasks.is_empty() {
            return;
        }
        for (item, ..) in &tasks {
            let title = item.title.clone();
            self.names.cleanup.insert(item.id.clone(), title);
        }
        let operations = tasks
            .iter()
            .map(|(item, ..)| Operation::Clean(item.id.clone()))
            .collect();
        let titles = tasks
            .iter()
            .map(|(item, ..)| Some(item.title.clone()))
            .collect();
        let ended = tasks
            .iter()
            .map(|(_, outcome, kept)| (*outcome, kept.clone()))
            .collect();
        let activity = self.activity_store.clone().and_then(|store| {
            store
                .record("auto", operations, titles, started_at, ended)
                .ok()
        });
        let waiting = tasks
            .into_iter()
            .enumerate()
            .filter(|(_, (_, outcome, _))| *outcome == Outcome::Waiting)
            .map(|(index, (item, ..))| WaitingClean {
                item,
                activity: activity.map(|id| (id, index)).into_iter().collect(),
            })
            .collect();
        self.keep_waiting(waiting);
        self.refresh_activity();
    }
    /// Try the cleanup tasks waiting for a build again, at most once a
    /// minute and only while nothing else runs. The window calls this on a
    /// timer; a task still waiting just keeps waiting.
    pub fn retry_waiting_cleans(&mut self) {
        self.retry_waiting_cleans_at(epoch_seconds());
    }

    pub(super) fn retry_waiting_cleans_at(&mut self, now: u64) {
        if self.waiting_cleans.is_empty()
            || now < self.cleans_tried_at.saturating_add(RETRY_CLEANS_EVERY)
            || self.worker.is_some()
            || self.pending.is_some()
            || self.queued.is_some()
            || self.validated_confirmed.is_some()
            || !self.confirmed_queue.is_empty()
        {
            return;
        }
        let items = self
            .waiting_cleans
            .iter()
            .map(|waiting| waiting.item.clone())
            .collect();
        self.cleans_tried_at = now;
        // Behind anything the person asks for, like a background check.
        self.background = true;
        self.start(Job::RetryCleans(items));
    }
    /// Settle the waiting tasks a retry ran in Activity. Those still waiting,
    /// or that the retry didn't reach, keep waiting.
    pub(super) fn finish_retried_cleans(&mut self, items: &[CleanupItem], ran: &Batch) {
        let store = self.activity_store.clone();
        let mut cleaned = false;
        for (item, step) in items.iter().zip(&ran.steps) {
            if matches!(step.outcome, Outcome::Waiting | Outcome::Cancelled) {
                continue;
            }
            let Some(at) = self
                .waiting_cleans
                .iter()
                .position(|waiting| waiting.item.id == item.id)
            else {
                continue;
            };
            let waiting = self.waiting_cleans.remove(at);
            cleaned |= step.outcome == Outcome::Finished;
            if let Some(store) = &store {
                for (id, index) in waiting.activity {
                    let _ = store.settle(id, index, step.outcome, step.kept.clone());
                }
            }
        }
        if cleaned {
            // Cleaning may remove packages, images and caches lists show.
            self.apply(Ok(Payload::Written(OperationOutcome::default())));
        }
        self.refresh_activity();
    }
    pub fn set_allow_removals(&mut self, allowed: bool) {
        self.allow_removals = allowed;
    }
    pub fn restart_app(&mut self, background: bool) -> bool {
        let Some(install) = self.install.clone() else {
            return false;
        };
        match install.relaunch(background) {
            Ok(()) => true,
            Err(error) => {
                self.set_status(format!(
                    "PkgDeck couldn't restart: {}",
                    sentence_tail(&plain_text(&error.to_string(), None))
                ));
                false
            }
        }
    }
    pub fn restore_system_approval(&mut self, approval: &str) {
        // The MacPorts-only entry of earlier versions covers too little to
        // keep showing as on; turning it on again replaces it.
        #[cfg(target_os = "macos")]
        let approval = if approval == "sudoers:macports" {
            ""
        } else {
            approval
        };
        self.set_system_approval(approval);
    }
    /// The authorization prompt runs independently of package operations.
    pub fn approval_pending(&self) -> bool {
        self.approval_worker.is_some()
    }
    pub fn allow_system_updates(&mut self, allow: bool) {
        if self.shutting_down || self.approval_pending() {
            return;
        }
        self.set_approval_error(String::new());
        let natives = self.natives;
        let host = (natives.host)();
        let (sender, receiver) = crate::wake::channel();
        let handle = thread::spawn(move || {
            let result = (natives.approve)(&host, allow, &Cancellation::default())
                .map(|key| if allow { key } else { String::new() })
                .map_err(|error| approval_error(&error));
            let _ = sender.send(result);
        });
        self.approval_worker = Some(ApprovalWorker { handle, receiver });
        self.sync_needs_poll();
    }
    pub(super) fn poll_approval(&mut self) {
        let Some(worker) = &self.approval_worker else {
            return;
        };
        let result = match worker.receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("The approval helper stopped without reporting a result.".to_string())
            }
        };
        let worker = self.approval_worker.take().expect("pending approval");
        let _ = worker.handle.join();
        match result {
            Ok(key) => self.set_system_approval(key),
            Err(error) => self.set_approval_error(error),
        }
    }
    /// After a background check: queue the updates it found as one
    /// automatic run, when that is on and nothing else is waiting. Returns
    /// how many updates the queued run leaves for you, or nothing when no
    /// run was queued.
    pub(super) fn schedule_auto_update(&mut self, report: &PackageReport) -> Option<u64> {
        use pkgdeck_core::unattended::{unattended, Unattended};
        self.auto_held = None;
        self.driver_in_use = false;
        if !self.auto_update
            || self.worker.is_some()
            || self.pending.is_some()
            || self.queued.is_some()
            || self.validated_confirmed.is_some()
            || !self.confirmed_queue.is_empty()
        {
            return None;
        }
        // Manual casks still tell us which versions need a password.
        if checked_sources(report).any(|source| source == "homebrew-cask") {
            let casks: Vec<_> = report
                .packages
                .iter()
                .filter(|p| p.id.backend == "homebrew-cask")
                .map(|p| (p.id.name.clone(), cask_version(p).to_owned()))
                .collect();
            self.needs_password.remember(&[], &casks);
        }
        let approved = self.approval_current();
        // A source whose check failed may have more to update than it said.
        let packages: Vec<Package> = report
            .packages
            .iter()
            .filter(|p| !report.failures.iter().any(|f| f.backend == p.id.backend))
            .filter(|p| !pkgdeck_core::backends::inventory_only(&p.id.backend))
            .filter(|p| !self.manual_sources.contains(&p.id.backend))
            .filter(|p| match unattended(&p.id.backend) {
                Unattended::User => true,
                Unattended::Approved => approved,
                Unattended::Never => false,
            })
            .cloned()
            .collect();
        let operations = automatic_plan(&packages, &self.needs_password, &self.failed_updates);
        if operations.is_empty() {
            return None;
        }
        // On battery or a metered connection, wait: check_updates tries
        // again once that's over. A build holds only the updates that could
        // change what it runs; the rest go ahead.
        let natives = self.natives;
        let hold = (natives.hold)(&(natives.host)(), self.waits);
        let (operations, held): (Vec<_>, Vec<_>) = match hold {
            Some(Hold::Build) => operations
                .into_iter()
                .partition(|operation| !waits_for_builds(operation.backend())),
            _ => (operations, vec![]),
        };
        let mut held_sources: Vec<String> = held
            .iter()
            .map(|operation| source_display_name(operation.backend()))
            .collect();
        held_sources.sort();
        held_sources.dedup();
        self.auto_held_sources = held_sources;
        self.auto_held = match hold {
            Some(Hold::Build) if held.is_empty() => None,
            hold => hold,
        };
        if matches!(hold, Some(Hold::Battery | Hold::Metered)) {
            return None;
        }
        // Everything else goes ahead while Cua Driver is working.
        let driver_in_use = operations
            .iter()
            .any(|operation| waits_while_used(operation.backend()))
            && !self.driver_is_idle();
        self.driver_in_use = driver_in_use;
        let (operations, in_use): (Vec<_>, Vec<_>) = operations
            .into_iter()
            .partition(|operation| !(driver_in_use && waits_while_used(operation.backend())));
        let left = report
            .packages
            .iter()
            .filter(|p| p.update_ready())
            .filter(|p| {
                !operations
                    .iter()
                    .chain(&held)
                    .chain(&in_use)
                    .any(|o| o.backend() == p.id.backend)
            })
            .count() as u64;
        if operations.is_empty() {
            // An update that's only waiting for Cua Driver to go idle will
            // run by itself, so it isn't announced as one to do by hand.
            return driver_in_use.then_some(left);
        }
        let versions = packages
            .iter()
            .filter(|p| p.id.backend == "homebrew-cask")
            .map(|p| (p.id.clone(), cask_version(p).to_owned()))
            .collect();
        self.cask_versions = versions;
        self.auto_run_updates = report
            .packages
            .iter()
            .filter(|p| p.installed_version.is_some() && p.update == UpdateAvailability::Available)
            .filter(|p| operations.iter().any(|o| covers_update(o, &p.id)))
            .map(|p| p.id.clone())
            .collect();
        // No page may have listed these yet, so the check names them.
        for package in &report.packages {
            let targeted = operations
                .iter()
                .any(|operation| package_target(operation) == Some(&package.id));
            if targeted && !package.display_name.trim().is_empty() {
                self.names
                    .insert(package.id.clone(), package.display_name.clone());
            }
        }
        let names = self.names_for(&operations);
        let saved = names.of(&operations);
        self.names.extend(names);
        let activity_id = self.activity_store.clone().and_then(|store| {
            store
                .begin("auto", operations.clone(), saved, State::Queued)
                .ok()
        });
        self.validated_confirmed = Some(Confirmed {
            job: Job::AutoUpgrade(operations, self.allow_removals),
            activity_id,
            cleanup_preview: vec![],
        });
        self.sync_needs_poll();
        Some(left)
    }
    pub fn set_check_interval(&mut self, minutes: i32) {
        let seconds = u64::try_from(minutes).unwrap_or(0).saturating_mul(60);
        self.background_schedule.set_interval(seconds);
    }
    pub fn restore_notification_history(&mut self, history: &str) {
        self.background_schedule.restore_notifications(history);
        let saved = self.background_schedule.notification_history();
        self.set_notification_history(saved);
    }
    pub fn acknowledge_notification(&mut self) {
        self.background_schedule.acknowledge_notification();
        let saved = self.background_schedule.notification_history();
        self.set_notification_history(saved);
    }
    /// Remember which updates of a finished change failed because of the
    /// update itself, so automatic runs and Update all skip them, and
    /// forget the ones that worked. One stopped by a cancel, the password
    /// prompt or a helper that didn't start isn't remembered: it can work
    /// next time. Casks that stopped for the password are remembered apart.
    pub(super) fn remember_update_outcomes(
        &mut self,
        job: &Job,
        result: &Result<Payload, EngineError>,
        password_casks: &[PackageId],
    ) {
        let operations = job.operations();
        // How each change ended, and whether it failed because of itself.
        let ended: Vec<(Outcome, bool)> = match result {
            Ok(Payload::Batch(ran)) => ran
                .steps
                .iter()
                .map(|step| (step.outcome, step.blamed))
                .collect(),
            Ok(_) => vec![(Outcome::Finished, false); operations.len()],
            // One change on its own failed as a whole.
            Err(error) if operations.len() == 1 => vec![(Outcome::Failed, error.blames_change())],
            Err(_) => return,
        };
        let version = |id: &PackageId| -> Option<String> {
            self.packages
                .iter()
                .find(|package| package.id == *id)
                .and_then(|package| package.candidate_version.clone())
                .or_else(|| self.cask_versions.get(id).cloned())
        };
        let mut failures = Vec::new();
        let mut worked = Vec::new();
        let mut needed = Vec::new();
        for (operation, (outcome, blamed)) in operations.iter().zip(ended) {
            let Operation::Upgrade(id) = operation else {
                continue;
            };
            match outcome {
                Outcome::Finished => worked.push(id.clone()),
                Outcome::Failed if password_casks.contains(id) => {
                    needed.extend(version(id).map(|version| (id.name.clone(), version)));
                }
                Outcome::Failed if blamed => {
                    failures.extend(version(id).map(|version| (id.clone(), version)));
                }
                // Cancelled, left for later, or stopped by something other
                // than the update: it says nothing about the update.
                _ => {}
            }
        }
        if failures.is_empty() && worked.is_empty() && needed.is_empty() {
            return;
        }
        let worked_casks: Vec<String> = worked
            .iter()
            .filter(|id| id.backend == "homebrew-cask")
            .map(|id| id.name.clone())
            .collect();
        self.failed_updates.remember(&failures, &worked);
        // Automatic runs remember theirs once the run ends.
        if !matches!(job, Job::AutoUpgrade(..)) {
            self.needs_password.update(&needed, &worked_casks);
        }
        self.publish_held_updates();
    }
    /// Forgets the failed rows a complete look shows done anyway, such as
    /// an update made some other way or a cleanup task that is gone. The
    /// failure goes too once none of its steps is left.
    pub(super) fn settle_failures(&mut self, cleanup: Option<&[CleanupItem]>) {
        let view = self.active_view.clone();
        let updates = self.updates_view;
        let packages = &self.packages;
        let successful = self.successful_sources();
        let answered = |backend: &str| {
            (if cleanup.is_some() {
                self.source_filter.is_empty()
                    || self.source_filter.iter().any(|source| source == backend)
            } else {
                successful.iter().any(|source| source == backend)
            }) && !self
                .failures
                .iter()
                .any(|failure| failure.backend == backend)
        };
        let done = |operation: &Operation| match operation {
            Operation::Clean(id) => cleanup.is_some_and(|items| {
                answered(&id.backend) && !items.iter().any(|item| item.id == *id)
            }),
            _ if cleanup.is_some() => false,
            Operation::Upgrade(id) => {
                updates
                    && answered(&id.backend)
                    && !packages
                        .iter()
                        .any(|p| p.id == *id && p.update == UpdateAvailability::Available)
            }
            Operation::Install(id) => packages
                .iter()
                .any(|p| p.id == *id && p.installed_version.is_some()),
            Operation::Remove(id) => {
                view == "Installed"
                    && answered(&id.backend)
                    && !packages.iter().any(|p| p.id == *id)
            }
            _ => false,
        };
        let failed: Vec<_> = self
            .failed
            .iter()
            .filter(|(operation, _)| !done(operation))
            .cloned()
            .collect();
        let settled = self.retry_job.as_ref().is_some_and(|job| {
            let operations = job.operations();
            !operations.is_empty() && operations.iter().all(&done)
        });
        if failed.len() != self.failed.len() {
            self.failed = failed;
            self.publish_failed_rows();
        }
        if settled {
            self.dismiss_failure();
        }
    }
    pub(super) fn publish_failed_rows(&mut self) {
        let rows: Vec<Value> = self
            .failed
            .iter()
            .filter_map(|(operation, reason)| {
                let target = match operation {
                    Operation::Clean(id) => {
                        json!({"source": id.backend, "cleanup_key": id.key})
                    }
                    _ => target_row(package_target(operation)?),
                };
                Some(json!({"target": target, "reason": reason}))
            })
            .collect();
        self.set_failed_rows(encoded(rows));
    }
    /// Which rows this finished change failed on, and why; the ones that
    /// worked are forgotten.
    pub(super) fn remember_failed_rows(
        &mut self,
        job: &Job,
        result: &Result<Payload, EngineError>,
    ) {
        let operations = job.operations();
        let sudo = self.sudo;
        let outcomes: Vec<(Operation, Option<String>)> = match result {
            // A task waiting for a build hasn't failed.
            Err(error)
                if is_cancelled(error)
                    || matches!(
                        error,
                        EngineError::Refused {
                            refusal: Refusal::Building,
                            ..
                        }
                    ) =>
            {
                return;
            }
            Err(error) => operations
                .into_iter()
                .map(|operation| {
                    let reason = plain_error(error, Some(operation.backend()), sudo);
                    (operation, Some(reason))
                })
                .collect(),
            Ok(Payload::Batch(ran)) => operations
                .into_iter()
                .zip(&ran.steps)
                .filter_map(|(operation, step)| match step.outcome {
                    Outcome::Finished => Some((operation, None)),
                    Outcome::Failed => Some((operation, Some(step.said.text(sudo)))),
                    _ => None,
                })
                .collect(),
            Ok(_) => operations
                .into_iter()
                .map(|operation| (operation, None))
                .collect(),
        };
        let mut failed = self.failed.clone();
        for (operation, reason) in outcomes {
            if !matches!(
                operation,
                Operation::Install(_)
                    | Operation::Remove(_)
                    | Operation::Upgrade(_)
                    | Operation::Clean(_)
            ) {
                continue;
            }
            failed.retain(|(old, _)| *old != operation);
            if let Some(reason) = reason {
                failed.push((operation, reason));
            }
        }
        self.failed = failed;
        self.publish_failed_rows();
    }
    /// The updates the Updates page marks: ones that failed last time, and
    /// casks that need the password. Each still waits at that version.
    pub(super) fn publish_held_updates(&mut self) {
        let candidate = |backend: &str, name: &str, id: Option<&PackageId>| {
            self.packages
                .iter()
                .find(|p| {
                    id.map_or(p.id.backend == backend && p.id.name == name, |id| {
                        p.id == *id
                    })
                })
                .map(|p| cask_version(p).to_owned())
        };
        let mut held: Vec<Value> = self
            .failed_updates
            .updates()
            .iter()
            .filter(|update| {
                candidate("", "", Some(&update.id)).is_none_or(|version| version == update.version)
            })
            .map(|update| {
                let id = &update.id;
                json!({"reason": "failed", "source": id.backend, "name": id.name,
                    "identity": [id.backend, id.name, id.architecture, id.remote, id.scope, id.reference]})
            })
            .collect();
        held.extend(
            self.needs_password
                .casks()
                .filter(|(name, version)| {
                    candidate("homebrew-cask", name, None).is_none_or(|current| current == *version)
                })
                .map(|(name, _)| json!({"reason": "password", "source": "homebrew-cask", "name": name})),
        );
        self.set_held_updates(encoded(json!(held)));
    }
    pub(super) fn finish_background_check(&mut self, report: PackageReport) {
        // Updated by hand or replaced by a newer version: try it again.
        let answered: Vec<_> = checked_sources(&report).collect();
        let waiting: Vec<(PackageId, String)> = report
            .packages
            .iter()
            .filter(|p| p.update == UpdateAvailability::Available)
            .map(|p| (p.id.clone(), cask_version(p).to_owned()))
            .collect();
        self.failed_updates.keep_waiting(&answered, &waiting);
        let result = self.background_schedule.complete(&report);
        let checked = epoch_seconds();
        let failures: Vec<_> = report
            .failures
            .iter()
            .map(|failure| json!({"source": failure.backend, "kind": failure_kind(&failure.error)}))
            .collect();
        // An automatic update tells what it did when it finishes, instead
        // of announcing updates it is about to install. The ones it leaves
        // for you are announced still.
        let left = self.schedule_auto_update(&report);
        let automatic = left.is_some();
        if !automatic {
            self.schedule_auto_clean();
        }
        if left == Some(0) {
            self.background_schedule.acknowledge_notification();
        }
        let saved = self.background_schedule.notification_history();
        self.set_notification_history(saved);
        let waiting = self.auto_held.map(Hold::key);
        let waiting_for = self.held_for_builds().to_vec();
        let driver_in_use = self.driver_in_use;
        self.set_background_state(encoded(json!({"last_check": checked, "available": result.count, "failures": failures, "notify": result.notify && left != Some(0), "manual": left, "waiting": waiting, "waiting_for": waiting_for, "driver_in_use": driver_in_use})));
    }
    pub(super) fn finish_background_error(&mut self, error: &EngineError) {
        let available = serde_json::from_str::<Value>(self.background_state())
            .ok()
            .and_then(|state| state["available"].as_u64())
            .unwrap_or(0);
        let checked = epoch_seconds();
        let failures: Vec<_> = match error {
            EngineError::Incomplete(sources) => sources
                .iter()
                .map(
                    |source| json!({"source": source.backend, "kind": failure_kind(&source.error)}),
                )
                .collect(),
            _ => vec![json!({"source": "check", "kind": failure_kind(error)})],
        };
        self.set_background_state(encoded(json!({"last_check": checked, "available": available, "failures": failures, "notify": false})));
    }
}
