use super::*;

/// Progress of the running change, for the progress bar and for marking
/// the rows it changes. See `snapshot` for the fields the frontend reads.
pub(super) struct ProgressState {
    pub(super) activity_id: Option<u64>,
    pub(super) label: String,
    pub(super) done: usize,
    pub(super) total: usize,
    pub(super) operations: Vec<Operation>,
    /// The operation that started last; before the first one starts, the
    /// job's only operation, if it has just one.
    pub(super) current: Option<Operation>,
    /// The steps running now, in the order they started. Steps of
    /// different sources can run at once.
    pub(super) running: Vec<Step>,
    /// Rows a whole-source step is expected to update, by source, from
    /// the Updates list (see `with_rows`).
    pub(super) rows: BTreeMap<String, Vec<PackageId>>,
    /// Packages already done, successfully or not.
    pub(super) finished: Vec<PackageId>,
    /// Packages whose change succeeded, in the order they finished.
    pub(super) succeeded: Vec<PackageId>,
    pub(super) names: Names,
}
/// A running step of a change.
pub(super) struct Step {
    pub(super) operation: Operation,
    pub(super) label: String,
    /// The package a whole-source step reported it is working on now.
    pub(super) item: Option<PackageId>,
    pub(super) transferred: u64,
    pub(super) transfer_total: Option<u64>,
}
impl Step {
    /// How far its transfer is, from 0 to 1, when it has one.
    pub(super) fn fraction(&self) -> Option<f64> {
        self.transfer_total
            .map(|total| (self.transferred as f64 / total as f64).min(1.0))
    }
}
impl ProgressState {
    /// Counts each package a whole-source step updates as a step of its
    /// own, using the rows with updates in `packages`, so "Update all"
    /// reads "3 of 12" packages instead of "1 of 2" sources.
    pub(super) fn with_rows(mut self, packages: &[Package]) -> Self {
        for operation in &self.operations {
            if let Operation::UpgradeAll { backend } = operation {
                let rows: Vec<_> = packages
                    .iter()
                    .filter(|p| {
                        p.id.backend == *backend
                            && p.installed_version.is_some()
                            && p.update == UpdateAvailability::Available
                    })
                    .map(|p| p.id.clone())
                    .collect();
                for package in packages.iter().filter(|p| rows.contains(&p.id)) {
                    self.names
                        .entry(package.id.clone())
                        .or_insert_with(|| package.display_name.clone());
                }
                if !rows.is_empty() {
                    self.total += rows.len() - 1;
                }
                self.rows.insert(backend.clone(), rows);
            }
        }
        self
    }
    /// A whole-source step moved on to the package `name` (as its source
    /// names it: the row's name or the name people see). The package
    /// before it is done. False when no row of that source matches.
    pub(super) fn move_to(&mut self, backend: &str, name: &str) -> bool {
        let Some(id) = self.rows.get(backend).and_then(|rows| {
            rows.iter()
                .find(|id| {
                    id.name == name || self.names.get(*id).is_some_and(|shown| shown == name)
                })
                .cloned()
        }) else {
            return false;
        };
        let label = format!(
            "Update {}",
            self.names.get(&id).expect("`with_rows` names every row")
        );
        let step = self.step(&Operation::UpgradeAll {
            backend: backend.into(),
        });
        step.label.clone_from(&label);
        let previous = step.item.replace(id.clone());
        if let Some(previous) = previous.filter(|previous| *previous != id) {
            self.finish(previous, false);
        }
        self.label = label;
        true
    }
    /// The running step of `operation`, which started now if it wasn't
    /// running yet.
    pub(super) fn step(&mut self, operation: &Operation) -> &mut Step {
        let index = match self
            .running
            .iter()
            .position(|step| step.operation == *operation)
        {
            Some(index) => index,
            None => {
                self.running.push(Step {
                    operation: operation.clone(),
                    label: operation_title_named(operation, &self.names),
                    item: None,
                    transferred: 0,
                    transfer_total: None,
                });
                self.running.len() - 1
            }
        };
        &mut self.running[index]
    }
    /// Follows a line of output from a running whole-source step. Steps
    /// running at once share their output, so each source checks the line.
    pub(super) fn observe(&mut self, line: &str) -> bool {
        let sources: Vec<String> = self
            .running
            .iter()
            .filter_map(|step| match &step.operation {
                Operation::UpgradeAll { backend } => Some(backend.clone()),
                _ => None,
            })
            .collect();
        sources.iter().any(|backend| {
            pkgdeck_core::backends::output_package(backend, line)
                .is_some_and(|name| self.move_to(backend, &name))
        }) || self.move_to_cask(line)
    }
    /// Casks updating in one `brew` move on as it says which it's on: the
    /// one before is done, whether it worked is only known at the end.
    pub(super) fn move_to_cask(&mut self, line: &str) -> bool {
        let named = pkgdeck_core::backends::output_package("homebrew-cask", line);
        let operation = self
            .operations
            .iter()
            .find(|operation| {
                cask_update(operation)
                    && package_target(operation)
                        .is_some_and(|id| id.name.rsplit('/').next() == named.as_deref())
            })
            .cloned();
        let Some(operation) = operation else {
            return false;
        };
        if !self.running.iter().any(|step| cask_update(&step.operation)) {
            return false;
        }
        let moved_on: Vec<PackageId> = self
            .running
            .iter()
            .filter(|step| cask_update(&step.operation) && step.operation != operation)
            .filter_map(|step| package_target(&step.operation).cloned())
            .collect();
        for id in moved_on {
            self.finish(id, false);
        }
        self.running
            .retain(|step| !cask_update(&step.operation) || step.operation == operation);
        self.label = self.step(&operation).label.clone();
        self.current = Some(operation);
        true
    }
    /// Marks a package done and counts it once. Success is confirmed only
    /// when the operation finishes, not when its output moves to another row.
    pub(super) fn finish(&mut self, id: PackageId, ok: bool) {
        if ok && !self.succeeded.contains(&id) {
            self.succeeded.push(id.clone());
        }
        if !self.finished.contains(&id) {
            self.finished.push(id);
            self.done = (self.done + 1).min(self.total);
        }
    }
    pub(super) fn new(job: &Job, activity_id: Option<u64>, names: &Names) -> Self {
        let operations = job.operations();
        let label = operations
            .first()
            .map(|operation| operation_title_named(operation, names))
            .unwrap_or_else(|| match job {
                Job::ImportRepository(import) => format!("Add {} repository", import.name),
                Job::Repositories(Some(action)) => match &action.change {
                    repositories::Change::Add { .. } => format!("Add {} repository", action.name),
                    repositories::Change::Remove => format!("Remove {} repository", action.name),
                    repositories::Change::SetEnabled { enabled: true } => {
                        format!("Enable {} repository", action.name)
                    }
                    repositories::Change::SetEnabled { enabled: false } => {
                        format!("Disable {} repository", action.name)
                    }
                    repositories::Change::SetPriority { .. } => {
                        format!("Change {} priority", action.name)
                    }
                    repositories::Change::OpenEditor => "Open software sources".into(),
                },
                _ => "Working".into(),
            });
        let current = match operations.as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        };
        Self {
            activity_id,
            label,
            done: 0,
            total: operations.len().max(1),
            operations,
            current,
            running: vec![],
            rows: BTreeMap::new(),
            finished: vec![],
            succeeded: vec![],
            names: names.clone(),
        }
    }
    pub(super) fn apply(&mut self, event: &Event) {
        match event {
            // A cask in the same `brew` as one running waits for its turn.
            Event::Started(operation)
                if cask_update(operation)
                    && self.running.iter().any(|step| cask_update(&step.operation)) => {}
            Event::Started(operation) => {
                self.running.retain(|step| step.operation != *operation);
                self.label = self.step(operation).label.clone();
                self.current = Some(operation.clone());
            }
            Event::Progress {
                operation: Operation::UpgradeAll { backend },
                progress: Progress::Package(name),
            } => {
                self.move_to(backend, name);
            }
            Event::Progress {
                operation,
                progress: Progress::Transfer { completed, total },
            } => {
                let step = self.step(operation);
                step.transferred = *completed;
                step.transfer_total = (*total).filter(|total| *total > 0);
            }
            Event::Finished { operation, result } => {
                let rows = match operation {
                    Operation::UpgradeAll { backend } => {
                        self.rows.get(backend).cloned().unwrap_or_default()
                    }
                    _ => package_target(operation).cloned().into_iter().collect(),
                };
                if rows.is_empty() {
                    self.done = (self.done + 1).min(self.total);
                }
                for id in rows {
                    self.finish(id, result.is_ok());
                }
                self.running.retain(|step| step.operation != *operation);
                // What still runs, if anything, is what the card names.
                if let Some(last) = self.running.last() {
                    self.label.clone_from(&last.label);
                    self.current = Some(last.operation.clone());
                }
            }
            Event::Progress { .. } => {}
        }
    }
    /// How far the whole change is, from 0 to 1, when that is known: from
    /// finished steps of a batch plus the running step's transfer. A single
    /// step without a transfer size has no known fraction.
    pub(super) fn fraction(&self) -> Option<f64> {
        if self.done >= self.total {
            Some(1.0)
        } else if self.total > 1 {
            let steps: f64 = self.running.iter().filter_map(Step::fraction).sum();
            Some(((self.done as f64 + steps) / self.total as f64).min(1.0))
        } else {
            self.running.last().and_then(Step::fraction)
        }
    }
    /// The step the card shows the transfer of: the only one running.
    pub(super) fn transfer(&self) -> Option<&Step> {
        match self.running.as_slice() {
            [one] => Some(one),
            _ => None,
        }
    }
    pub(super) fn snapshot(&self) -> String {
        let targets: Vec<_> = self
            .operations
            .iter()
            .flat_map(|operation| match operation {
                Operation::UpgradeAll { backend } => {
                    self.rows.get(backend).cloned().unwrap_or_default()
                }
                _ => package_target(operation).cloned().into_iter().collect(),
            })
            .map(|id| target_row(&id))
            .collect();
        let sources: Vec<_> = self
            .operations
            .iter()
            .filter_map(|operation| match operation {
                Operation::UpgradeAll { backend } => Some(backend.clone()),
                _ => None,
            })
            .collect();
        let current = self.current.as_ref();
        let item = self
            .running
            .iter()
            .find(|step| Some(&step.operation) == current)
            .and_then(|step| step.item.as_ref());
        let running: Vec<_> = self
            .running
            .iter()
            .map(|step| {
                json!({
                    "current": step.item.as_ref().or_else(|| package_target(&step.operation)).map(target_row),
                    "source": step.operation.backend(),
                })
            })
            .collect();
        let label = match self.running.len() {
            0 | 1 => running_label(&self.label),
            count => format!(
                "{} and {} more",
                running_label(&self.label).trim_end_matches('…'),
                count - 1
            ),
        };
        let transfer = self.transfer();
        encoded(json!({
            "activity_id": self.activity_id,
            "label": label,
            "done": self.done,
            "total": self.total,
            "transferred": transfer.map_or(0, |step| step.transferred),
            "transfer_total": transfer.and_then(|step| step.transfer_total),
            "fraction": self.fraction(),
            "targets": targets,
            "sources": sources,
            "action": current.map_or("", operation_kind),
            "current": item.or_else(|| current.and_then(package_target)).map(target_row),
            "running": running,
            // A check mark only for what's known to have worked.
            "finished": self.succeeded.iter().map(target_row).collect::<Vec<_>>(),
            "passed": self
                .finished
                .iter()
                .filter(|id| !self.succeeded.contains(id))
                .map(target_row)
                .collect::<Vec<_>>(),
            "current_source": current.map(Operation::backend),
        }))
    }
    /// What the batch changed, for the Updates list: the sources it ran on
    /// and the rows that succeeded. Empty for a single change, which has no
    /// batch marks.
    pub(super) fn batch_result(&self) -> String {
        if self.total <= 1 {
            return encoded(json!({"sources": [], "finished": []}));
        }
        let mut sources: Vec<&str> = Vec::new();
        for operation in &self.operations {
            let backend = operation.backend();
            if !sources.contains(&backend) {
                sources.push(backend);
            }
        }
        let finished: Vec<Value> = self.succeeded.iter().map(target_row).collect();
        encoded(json!({"sources": sources, "finished": finished}))
    }
}
