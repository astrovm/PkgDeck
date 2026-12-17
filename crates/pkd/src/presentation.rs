//! Human-readable command-line presentation.
use pkgdeck_core::{
    engine::{EngineError, Refusal},
    package::{is_rebuild, known_version, Operation, PackageId, Scope},
};
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

pub fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}
/// One-cell markers that read well with or without color.
pub fn package_marker(installed: bool, update: bool) -> &'static str {
    if update {
        "↑"
    } else if installed {
        "●"
    } else {
        "○"
    }
}
fn target(id: &PackageId) -> String {
    // The App Store ID only selects the app; people know it by name.
    if id.backend == "mas" {
        return clean(&id.name);
    }
    clean(id.reference.as_deref().unwrap_or(&id.name))
}
/// The name people know a source by ("APT", "Flatpak"), for sentences.
pub fn source_name(backend: &str) -> String {
    clean(pkgdeck_core::backends::display_name(backend))
}
/// "all APT packages", "all Docker images", "all firmware".
fn everything_from(backend: &str) -> String {
    let name = source_name(backend);
    match backend {
        "fwupd" => "all firmware".into(),
        _ if name.ends_with(" images") || name.ends_with(" Casks") => format!("all {name}"),
        _ => format!("all {name} packages"),
    }
}
/// Short imperative title for a planned change, such as "Install neovim".
pub fn operation_title(op: &Operation) -> String {
    match op {
        Operation::Refresh { backend } => format!("Refresh {}", source_name(backend)),
        Operation::UpgradeAll { backend } => format!("Update {}", everything_from(backend)),
        Operation::Clean(id) => format!("Clean up {}", clean(&id.key)),
        Operation::Install(id) => format!("Install {}", target(id)),
        Operation::Remove(id) => format!("Remove {}", target(id)),
        Operation::Upgrade(id) => format!("Update {}", target(id)),
    }
}
/// What PkgDeck is doing right now, for the spinner.
pub fn operation_progress(op: &Operation) -> String {
    match op {
        Operation::Refresh { backend } => format!("Refreshing {}", source_name(backend)),
        Operation::UpgradeAll { backend } => format!("Updating {}", everything_from(backend)),
        Operation::Clean(id) => format!("Cleaning up {}", clean(&id.key)),
        Operation::Install(id) => format!("Installing {}", target(id)),
        Operation::Remove(id) => format!("Removing {}", target(id)),
        Operation::Upgrade(id) => format!("Updating {}", target(id)),
    }
}
/// Where a change happens: the source, plus architecture and scope when they matter.
pub fn operation_context(op: &Operation) -> String {
    match op {
        Operation::Refresh { .. } | Operation::UpgradeAll { .. } => String::new(),
        Operation::Clean(id) => source_name(&id.backend),
        Operation::Install(id) | Operation::Remove(id) | Operation::Upgrade(id) => {
            let mut parts = vec![source_name(&id.backend)];
            // Architecture only tells native packages apart (amd64 vs i386).
            if matches!(id.backend.as_str(), "apt" | "dnf" | "pacman" | "zypper")
                && !matches!(id.architecture.as_str(), "" | "all" | "any" | "noarch")
            {
                parts.push(clean(&id.architecture));
            }
            match id.scope {
                Scope::User { .. } => parts.push("user".into()),
                Scope::System if id.backend == "flatpak" => parts.push("system".into()),
                _ => {}
            }
            parts.join(", ")
        }
    }
}
fn operation_icon(paint: Paint, op: &Operation) -> String {
    match op {
        Operation::Install(_) => paint.green("+"),
        Operation::Remove(_) => paint.red("-"),
        Operation::Upgrade(_) | Operation::UpgradeAll { .. } => paint.cyan("↑"),
        Operation::Refresh { .. } => paint.cyan("↻"),
        Operation::Clean(_) => paint.yellow("~"),
    }
}
/// Title plus context on one line, without color.
#[cfg(test)]
fn operation(op: &Operation) -> String {
    operation_line(Paint(false), op)
}
fn operation_line(paint: Paint, op: &Operation) -> String {
    let context = operation_context(op);
    if context.is_empty() {
        operation_title(op)
    } else {
        format!("{}  {}", operation_title(op), paint.dim(&context))
    }
}
/// The review shown before asking to apply changes. `notes` are extra
/// details for one change, such as an APT transaction preview.
pub fn plan(operations: &[Operation], notes: &[(Operation, String)], color: bool) -> String {
    let paint = Paint(color);
    let count = operations.len();
    let mut output = paint.bold(&format!(
        "{count} change{}",
        if count == 1 { "" } else { "s" }
    ));
    for op in operations {
        output.push_str(&format!(
            "\n  {} {}",
            operation_icon(paint, op),
            operation_line(paint, op)
        ));
        for (_, note) in notes.iter().filter(|(noted, _)| noted == op) {
            for line in note.lines().filter(|line| !line.trim().is_empty()) {
                output.push_str(&format!("\n      {}", paint.dim(&clean(line.trim()))));
            }
        }
    }
    output
}
fn capability_verb(capability: &str) -> String {
    match capability {
        "search" => "search".into(),
        "details" => "show package details".into(),
        "installed" => "list installed packages".into(),
        "install" => "install packages".into(),
        "remove" => "remove packages".into(),
        "refresh" => "refresh package lists".into(),
        "upgrade" => "update packages".into(),
        "clean" => "clean up".into(),
        other => clean(other),
    }
}
/// A plain-language error, with what to do next when there is something to do.
pub fn error_message(error: &EngineError) -> String {
    serde_json::to_value(error).map_or_else(|_| clean(&error.to_string()), |v| error_text(&v))
}
/// "1.0 → 2.0", or "2.1.0 (new build)" when the source rebuilt the same
/// version, as Flatpak does. An empty version is unknown.
fn update_versions(package: &Value) -> String {
    let (old, new) = (
        known_version(package["installed_version"].as_str()),
        known_version(package["candidate_version"].as_str()),
    );
    match (old, new) {
        (Some(old), Some(new)) if old == new => format!("{} (new build)", clean(old)),
        (Some(old), Some(new)) => format!("{} → {}", clean(old), clean(new)),
        (Some(version), None) | (None, Some(version)) => clean(version),
        (None, None) => "Unknown".into(),
    }
}
/// The same wording for an error already serialized in a report, without
/// the " (os error 13)" code Rust adds to a system error.
pub fn error_text(error: &Value) -> String {
    pkgdeck_core::process::without_os_code(&error_words(error))
}
fn error_words(error: &Value) -> String {
    let field = |v: &Value, key: &str| clean(v[key].as_str().unwrap_or_default());
    match error {
        Value::String(kind) => match kind.as_str() {
            "Cancelled" => "Cancelled.".into(),
            "NotFound" => "No package has that exact name. Use `pkd search` to find it.".into(),
            other => clean(other),
        },
        Value::Object(fields) if fields.len() == 1 => {
            let (kind, inner) = fields.iter().next().expect("one field");
            match kind.as_str() {
                "Execution" => execution_text(inner),
                "Unsupported" => format!(
                    "{} can't {}.",
                    source_name(&field(inner, "backend")),
                    capability_verb(inner["capability"].as_str().unwrap_or_default())
                ),
                "Unavailable" => format!(
                    "PkgDeck couldn't use {}: {}",
                    source_name(&field(inner, "backend")),
                    field(inner, "reason")
                ),
                "Refused" => serde_json::from_value::<Refusal>(inner["refusal"].clone())
                    .map_or_else(|_| value(error), |refusal| refusal.to_string()),
                "InvalidResponse" => {
                    let backend = field(inner, "backend");
                    // A part of PkgDeck such as "repositories" isn't a source.
                    if pkgdeck_core::backends::BACKEND_IDS.contains(&backend.as_str()) {
                        format!("{}: {}", source_name(&backend), field(inner, "reason"))
                    } else {
                        field(inner, "reason")
                    }
                }
                "Incomplete" => {
                    let failed: Vec<_> = inner
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(failure_text)
                        .collect();
                    format!(
                        "Some sources didn't answer, so nothing was changed. {} Try again, or leave them out with --from.",
                        failed.join(" ")
                    )
                }
                "Ambiguous" => format!(
                    "{} packages have this name. Pick one with --from, --arch, or --scope.",
                    inner.as_array().map_or(0, Vec::len)
                ),
                _ => value(error),
            }
        }
        other => value(other),
    }
}
fn execution_text(error: &Value) -> String {
    match error.as_str() {
        Some("AuthorizationDenied") => "Administrator access was denied. Run it again and enter your password, or add --auth polkit.".into(),
        Some("AuthorizationCancelled") => "Administrator access was cancelled. Nothing was changed.".into(),
        Some("LockBusy") => "Another package manager is running. Wait for it to finish, then try again.".into(),
        Some("Interrupted") => "The package manager was interrupted. Check its state before trying again.".into(),
        Some("TimedOut") => "The package manager took too long to answer.".into(),
        Some("Cancelled") => "Cancelled.".into(),
        Some("RunsAsRoot") => pkgdeck_core::host::ROOT_REFUSAL.into(),
        Some(other) => clean(other),
        None => {
            if let Some(text) = ["Invalid", "Io", "Disabled", "Helper"]
                .iter()
                .find_map(|kind| error.get(*kind).and_then(Value::as_str))
            {
                clean(text)
            } else if let Some(line) = error.get("Unreachable").and_then(Value::as_str) {
                format!(
                    "A repository couldn't be reached, so nothing was changed: {}. Try again when it's back.",
                    clean(line).trim_end_matches('.')
                )
            } else if let Some(result) = error.get("Failed") {
                format!("The package manager {}", outcome(result))
            } else {
                value(error)
            }
        }
    }
}
/// How a failed command ended, as the end of a sentence, from its
/// serialized result: "exited with code 1: error: …". Mirrors
/// `Completion::outcome` in the engine.
fn outcome(result: &Value) -> String {
    let ended = match (result["code"].as_i64(), result["signal"].as_i64()) {
        (Some(code), _) => format!("exited with code {code}"),
        (None, Some(signal)) => format!("was stopped by signal {signal}"),
        (None, None) => "was stopped".into(),
    };
    let stderr = result["stderr"].as_str().unwrap_or_default();
    match pkgdeck_core::process::failure_summary(stderr.as_bytes()) {
        Some(reason) => format!("{ended}: {reason}"),
        None => format!("{ended}."),
    }
}
/// A source's error as one sentence that names the source once, such as
/// "Cargo exited with code 1: error: rustup could not choose a version".
fn failure_text(failure: &Value) -> String {
    match failure["backend"].as_str() {
        Some(backend) => {
            let name = source_name(backend);
            if let Some(result) = failure["error"]["Execution"].get("Failed") {
                return format!("{name} {}", outcome(result));
            }
            let text = error_text(&failure["error"]);
            // Many errors already name their source first; don't repeat it.
            if text.starts_with(&format!("{name}:"))
                || text.starts_with(&format!("{name} "))
                || text.starts_with(&format!("PkgDeck couldn't use {name}:"))
            {
                text
            } else {
                format!("{name}: {text}")
            }
        }
        None => value(failure),
    }
}
/// Why a source's availability check failed, for `pkd sources`.
fn source_check_text(backend: &str, error: &Value) -> String {
    let name = source_name(backend);
    match error["Execution"].get("Failed") {
        Some(result) => {
            let stderr = result["stderr"].as_str().unwrap_or_default();
            match pkgdeck_core::process::failure_summary(stderr.as_bytes()) {
                Some(reason) => format!("Couldn't run {name}: {reason}"),
                None => format!("Couldn't run {name}: it {}", outcome(result)),
            }
        }
        None => format!("Couldn't check {name}: {}", error_text(error)),
    }
}
/// One finished change: a check, a dash when it was skipped, or a cross,
/// then the reason on its own line.
pub fn result_line(
    op: &Operation,
    error: Option<&str>,
    skipped: bool,
    deferred: bool,
    color: bool,
) -> String {
    let paint = Paint(color);
    let mut line = match error {
        None => format!("{} {}", paint.green("✓"), operation_line(paint, op)),
        Some(_) if skipped => format!("{} {}", paint.yellow("–"), operation_line(paint, op)),
        Some(_) => format!("{} {}", paint.red("✗"), operation_line(paint, op)),
    };
    if deferred {
        line.push_str(&paint.dim("  finished after you cancelled; changes were kept"));
    }
    if let Some(error) = error {
        let error = pkgdeck_core::process::without_os_code(&clean(error));
        let error = if skipped {
            paint.dim(&error)
        } else {
            paint.red(&error)
        };
        line.push_str(&format!("\n  {error}"));
    }
    line
}
/// Closing line for a batch of changes. After `pkd update`, sources whose
/// update information couldn't be fetched follow it.
pub fn operations_summary(data: &Value, color: bool) -> String {
    let paint = Paint(color);
    if data["updates"].is_array() {
        return refresh_summary(data, paint);
    }
    let mut summary = changes_summary(data, paint);
    if let Some(note) = waiting_note(data["waiting"].as_u64().unwrap_or(0), paint) {
        summary.push_str(&format!("\n{note}"));
    }
    for failure in data["refresh"]["failures"].as_array().into_iter().flatten() {
        summary.push_str(&failure_line(paint, &failure_text(failure)));
    }
    summary
}
/// Why `pkd upgrade` left updates out, and how to install one anyway.
fn waiting_note(count: u64, paint: Paint) -> Option<String> {
    (count > 0).then(|| {
        paint.dim(&format!(
            "{count} new release{} still waiting. `pkd upgrade <name>` installs one now.",
            if count == 1 { " is" } else { "s are" }
        ))
    })
}
/// The setting `pkd release-wait` shows.
fn release_wait_text(wait: &Value) -> String {
    if wait["enabled"] != true {
        return "New releases don't wait. Turn it on with `pkd release-wait 3d`.".into();
    }
    let hours = wait["hours"].as_u64().unwrap_or(0);
    let mut text = format!(
        "New releases wait {}. System sources never wait.",
        pkgdeck_core::release_wait::hours_text(u32::try_from(hours).unwrap_or(u32::MAX))
    );
    let skipped: Vec<_> = wait["skipped"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(source_name)
        .collect();
    if !skipped.is_empty() {
        text.push_str(&format!("\nThese don't wait: {}.", skipped.join(", ")));
    }
    text
}
/// The end of `pkd refresh`: the updates `pkd upgrade` would install, then
/// the sources that couldn't be refreshed or read.
fn refresh_summary(data: &Value, paint: Paint) -> String {
    let updates = data["updates"].as_array().map_or(&[][..], Vec::as_slice);
    let failures = data["failures"].as_array().map_or(&[][..], Vec::as_slice);
    let incomplete = !failures.is_empty()
        || data["operations"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|item| item["result"].get("Err").is_some());
    let waiting = data["waiting"].as_array().map_or(&[][..], Vec::as_slice);
    let kept_back = data["kept_back"].as_array().map_or(&[][..], Vec::as_slice);
    let mut output = if updates.is_empty() && (!waiting.is_empty() || !kept_back.is_empty()) {
        String::new()
    } else if updates.is_empty() && incomplete {
        "No updates found in the sources that answered.".to_string()
    } else if updates.is_empty() {
        paint.green("Everything is up to date.")
    } else {
        let count = updates.len();
        let mut text = paint.bold(&format!(
            "{count} update{} available:",
            if count == 1 { "" } else { "s" }
        ));
        for package in updates {
            let (name, _) = package_name(package);
            let version = update_versions(package);
            text.push_str(&format!(
                "\n  {} {name}  {}  {}",
                paint.cyan("↑"),
                paint.dim(&source_name(
                    package["id"]["backend"].as_str().unwrap_or_default()
                )),
                paint.cyan(&version)
            ));
        }
        text.push_str(&format!(
            "\n{}",
            paint.dim("Run `pkd upgrade` to install them.")
        ));
        text
    };
    if let Some(note) = waiting_note(waiting.len() as u64, paint) {
        if !output.is_empty() {
            output.push('\n');
        }
        output.push_str(&note);
    }
    if !kept_back.is_empty() {
        if !output.is_empty() {
            output.push('\n');
        }
        let count = kept_back.len();
        let noun = if count == 1 { "update" } else { "updates" };
        output.push_str(&format!("APT kept back {count} {noun}."));
    }
    for failure in failures {
        output.push_str(&failure_line(paint, &failure_text(failure)));
    }
    output
}
/// How a batch of changes went. A skipped change didn't fail: PkgDeck left
/// it alone, as its line says.
fn changes_summary(data: &Value, paint: Paint) -> String {
    let operations = data["operations"].as_array().map_or(&[][..], Vec::as_slice);
    let total = operations.len();
    let (skipped, failed) = operations
        .iter()
        .filter(|item| item["result"].get("Err").is_some())
        .fold((0, 0), |(skipped, failed), item| {
            if item["skipped"] == true {
                (skipped + 1, failed)
            } else {
                (skipped, failed + 1)
            }
        });
    let applied = total - failed - skipped;
    if total == 0 {
        paint.green("Nothing to do. Everything is up to date.")
    } else if failed == 0 && applied == 0 {
        paint.yellow(&if total == 1 {
            "Nothing was changed. The change was skipped.".to_owned()
        } else {
            format!("Nothing was changed. All {total} changes were skipped.")
        })
    } else if failed == 0 && skipped > 0 {
        paint.green(&format!(
            "Done. {applied} change{} applied, {skipped} skipped.",
            if applied == 1 { "" } else { "s" }
        ))
    } else if failed == 0 {
        paint.green(&format!(
            "Done. {total} change{} applied.",
            if total == 1 { "" } else { "s" }
        ))
    } else if skipped > 0 {
        paint.yellow(&format!(
            "{failed} of {total} changes failed, {skipped} skipped.{}",
            if applied > 0 {
                " The rest were applied."
            } else {
                ""
            }
        ))
    } else if failed == total {
        paint.red(&format!(
            "{} failed.",
            if total == 1 {
                "The change".into()
            } else {
                format!("All {total} changes")
            }
        ))
    } else {
        paint.yellow(&format!(
            "{failed} of {total} changes failed. The rest were applied."
        ))
    }
}
fn value(value: &Value) -> String {
    match value {
        Value::String(s) => clean(s),
        Value::Null => "Unavailable".into(),
        Value::Array(items) => items.iter().map(self::value).collect::<Vec<_>>().join(", "),
        Value::Object(fields) if fields.len() == 1 && fields.contains_key("Ok") => {
            self::value(&fields["Ok"])
        }
        Value::Object(fields) => fields
            .iter()
            .map(|(k, v)| format!("{}: {}", clean(k), self::value(v)))
            .collect::<Vec<_>>()
            .join("; "),
        other => other.to_string(),
    }
}
/// Separates a cell's full text from the shorter form a narrow column uses.
const SHORT: char = '\u{1f}';
/// A cell that reads `long` when it fits and `short` when it doesn't.
fn with_short(long: &str, short: &str) -> String {
    format!("{long}{SHORT}{short}")
}
/// The full text of a cell, without its short form.
fn long_text(text: &str) -> &str {
    text.split(SHORT).next().unwrap_or(text)
}
fn cell(text: &str, width: usize) -> String {
    let text = match text.split_once(SHORT) {
        Some((long, short)) if clean(long).width() > width => clean(short),
        Some((long, _)) => clean(long),
        None => clean(text),
    };
    let mut output = String::new();
    let clipped = text.width() > width;
    let limit = width.saturating_sub(usize::from(clipped));
    for c in text.chars() {
        let len = output.len();
        output.push(c);
        if output.width() > limit {
            output.truncate(len);
            break;
        }
    }
    if clipped && width > 0 {
        output.push('…');
    }
    let padding = width.saturating_sub(output.width());
    format!("{output}{}", " ".repeat(padding))
}
/// ANSI styling that disappears entirely when color is off.
#[derive(Clone, Copy)]
pub struct Paint(pub bool);
impl Paint {
    fn wrap(self, code: &str, text: &str) -> String {
        if self.0 && !text.is_empty() {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.into()
        }
    }
    pub fn bold(self, text: &str) -> String {
        self.wrap("1", text)
    }
    pub fn dim(self, text: &str) -> String {
        self.wrap("2", text)
    }
    pub(crate) fn green(self, text: &str) -> String {
        self.wrap("32", text)
    }
    fn cyan(self, text: &str) -> String {
        self.wrap("36", text)
    }
    fn yellow(self, text: &str) -> String {
        self.wrap("33", text)
    }
    fn red(self, text: &str) -> String {
        self.wrap("31", text)
    }
}
/// Style applied to a padded table cell; padding stays outside the escape codes.
type Style = fn(Paint, &str) -> String;
fn plain(_: Paint, text: &str) -> String {
    text.into()
}
/// "● VLC (org.videolan.VLC)": the id after the name is dimmed.
fn with_dim_id(paint: Paint, text: &str, main: Style) -> String {
    match text.rfind(" (") {
        Some(split) => format!(
            "{}{}",
            main(paint, &text[..split]),
            paint.dim(&text[split..])
        ),
        None => main(paint, text),
    }
}
fn green_named(paint: Paint, text: &str) -> String {
    with_dim_id(paint, text, Paint::green)
}
fn cyan_named(paint: Paint, text: &str) -> String {
    with_dim_id(paint, text, Paint::cyan)
}
/// "system", "user", or the environment path.
fn scope_text(scope: &Value) -> String {
    match scope_label(scope) {
        Some(label) => label.into(),
        None => match scope["environment"]["path"].as_str() {
            Some(path) => format!("environment {}", clean(path)),
            None => value(scope),
        },
    }
}
/// The name to show for a package, and whether it ends with its id in
/// parentheses: apps show their app name ("VLC (org.videolan.VLC)"), and
/// firmware and container images, whose ids are opaque, only their name.
fn package_name(package: &Value) -> (String, bool) {
    let id = value(&package["id"]["name"]);
    let display = package["display_name"]
        .as_str()
        .map(clean)
        .filter(|name| !name.trim().is_empty());
    match (package["id"]["backend"].as_str(), display) {
        (Some("fwupd" | "docker" | "podman"), Some(display)) => (display, false),
        (_, Some(display)) if display != id => (format!("{display} ({id})"), true),
        _ => (id, false),
    }
}
fn table(headers: &[&str], rows: &[Vec<(String, Style)>], width: usize, paint: Paint) -> String {
    // Drop trailing columns on narrow terminals; full metadata remains in `info`/JSON.
    let columns = if width < 60 {
        2
    } else if width < 90 {
        3
    } else {
        headers.len()
    }
    .min(headers.len());
    let gap = 2;
    let available = width.saturating_sub(gap * (columns - 1));
    // Size each column to its content, capped so the last column keeps room;
    // the last column takes whatever is left.
    let natural: Vec<usize> = (0..columns)
        .map(|i| {
            rows.iter()
                .map(|row| clean(long_text(&row[i].0)).width())
                .chain([headers[i].width()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let cap = |i: usize| match columns {
        2 => available * 60 / 100,
        _ if i == 0 => available * 36 / 100,
        _ => available * 24 / 100,
    };
    let mut widths: Vec<usize> = (0..columns)
        .map(|i| natural[i].min(cap(i)).max(3))
        .collect();
    let fixed: usize = widths[..columns - 1].iter().sum();
    widths[columns - 1] = available
        .saturating_sub(fixed)
        .min(natural[columns - 1])
        .max(3);
    let render = |cells: &[(String, Style)], header: bool| {
        cells
            .iter()
            .take(columns)
            .zip(&widths)
            .map(|((text, style), w)| {
                let padded = cell(text, *w);
                let content = padded.trim_end();
                let styled = if header {
                    paint.dim(content)
                } else {
                    style(paint, content)
                };
                format!("{styled}{}", " ".repeat(w - content.width()))
            })
            .collect::<Vec<_>>()
            .join(&" ".repeat(gap))
            // Trim the last column's padding after joining all the cells.
            .trim_end()
            .to_string()
    };
    let header_cells: Vec<(String, Style)> = headers
        .iter()
        .map(|h| ((*h).to_string(), plain as Style))
        .collect();
    let rule = widths.iter().sum::<usize>() + gap * (columns - 1);
    let mut result = render(&header_cells, true);
    result.push('\n');
    result.push_str(&paint.dim(&"─".repeat(rule.min(width))));
    for row in rows {
        result.push('\n');
        result.push_str(&render(row, false));
    }
    result
}
/// One ownership record of an executable, in words: "Installed by cowsay
/// (APT)". Records about another file (a symlink target) name that file.
fn owner_line(owner: &Value, candidate: &Value) -> String {
    let manager = source_name(owner["manager"].as_str().unwrap_or_default());
    let native = value(&owner["native_name"]);
    let path = value(&owner["path"]);
    let file = if owner["path"].is_null() || owner["path"] == candidate["path"] {
        String::new()
    } else {
        format!(" as {path}")
    };
    match owner["state"].as_str() {
        Some("known") => format!("Installed by {native} ({manager}){file}"),
        Some("ambiguous") => format!(
            "Installed by {native} ({manager}){file}, which matches several installed packages:"
        ),
        Some("unmatched") => format!(
            "{manager} lists {path} under {native}, but {native} isn't in the installed list"
        ),
        _ => format!("No package manager claims {path}"),
    }
}
/// Below 60 columns a table keeps two columns. Here the rest of each row
/// is too useful to drop, so it wraps onto indented lines under the row.
fn table_with_notes(
    headers: &[&str],
    rows: &[Vec<(String, Style)>],
    width: usize,
    paint: Paint,
) -> String {
    if width >= 60 || headers.len() <= 2 {
        return table(headers, rows, width, paint);
    }
    let rendered = table(&headers[..2], rows, width, paint);
    let mut lines = rendered.lines();
    let mut output: Vec<String> = lines.by_ref().take(2).map(str::to_string).collect();
    for (line, row) in lines.zip(rows) {
        output.push(line.to_string());
        let note: Vec<_> = row[2..]
            .iter()
            .map(|(text, _)| clean(long_text(text)))
            .filter(|text| !text.trim().is_empty())
            .collect();
        for wrapped in wrap(&note.join("  "), width.saturating_sub(4).max(8)) {
            output.push(format!("    {}", paint.dim(&wrapped)));
        }
    }
    output.join("\n")
}
/// Greedy word wrap by display width; long words are cut.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if candidate.width() <= width {
            line = candidate;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        line = if word.width() > width {
            cell(word, width).trim_end().to_string()
        } else {
            word.to_string()
        };
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}
fn failure_line(paint: Paint, detail: &str) -> String {
    let detail = pkgdeck_core::process::without_os_code(detail);
    format!("\n{} {detail}", paint.yellow("!"))
}
/// "already_installed" reads as "Already installed".
fn humanize(token: &str) -> String {
    let text = token.replace('_', " ");
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
fn scope_label(scope: &Value) -> Option<&'static str> {
    match scope {
        Value::String(s) if s == "system" => Some("system"),
        Value::Object(fields) if fields.contains_key("user") => Some("user"),
        _ => None,
    }
}
pub fn human(data: &Value, width: usize, color: bool) -> String {
    let width = width.clamp(24, 160);
    let paint = Paint(color);
    let mut output = String::new();
    if data["release_wait"].is_object() {
        return release_wait_text(&data["release_wait"]);
    }
    if let Some(items) = data["items"].as_array() {
        if items.is_empty() {
            output.push_str(&paint.green("Nothing to clean."));
        } else {
            let rows = items
                .iter()
                .map(|item| {
                    vec![
                        (
                            format!(
                                "{}:{}",
                                value(&item["id"]["backend"]),
                                value(&item["id"]["key"])
                            ),
                            Paint::bold as Style,
                        ),
                        (value(&item["title"]), plain as Style),
                        (
                            item["bytes"]
                                .as_u64()
                                .filter(|bytes| *bytes > 0)
                                .map(pkgdeck_core::disk::size)
                                .unwrap_or_default(),
                            plain as Style,
                        ),
                        (value(&item["summary"]), Paint::dim as Style),
                    ]
                })
                .collect::<Vec<_>>();
            output.push_str(&table(
                &["KEY", "TASK", "SIZE", "SUMMARY"],
                &rows,
                width,
                paint,
            ));
            // What --all frees: everything but data, which goes by name.
            let frees: u64 = items
                .iter()
                .filter(|item| item["kind"] != "data")
                .filter_map(|item| item["bytes"].as_u64())
                .sum();
            if frees > 0 {
                output.push_str(&format!(
                    "\n\n`pkd clean --all` frees about {}.",
                    pkgdeck_core::disk::size(frees)
                ));
            }
            output.push_str(&format!(
                "\n\n{}",
                paint.dim("Run one with `pkd clean <key>`, or all with `pkd clean --all`. Data is cleaned only by its key. Add --json to see each preview.")
            ));
        }
        let failures = data["failures"].as_array().map_or(&[][..], Vec::as_slice);
        let (unsupported, failed): (Vec<_>, Vec<_>) = failures.iter().partition(|failure| {
            failure["error"].get("Unsupported").is_some()
                || failure["error"].get("unsupported").is_some()
        });
        for failure in failed {
            output.push_str(&failure_line(paint, &failure_text(failure)));
        }
        if !unsupported.is_empty() {
            let names: Vec<_> = unsupported
                .iter()
                .map(|failure| source_name(failure["backend"].as_str().unwrap_or_default()))
                .collect();
            output.push_str(&format!(
                "\n\n{}",
                paint.dim(&format!("No cleanup tasks in: {}", names.join(", ")))
            ));
        }
    } else if let Some(packages) = data["packages"].as_array() {
        // Which of the three states appear, for a legend without noise.
        let mut states = [false; 3];
        let rows = packages
            .iter()
            .map(|p| {
                let installed = !p["installed_version"].is_null();
                let update = p["update"] == "available";
                let marker = package_marker(installed, update);
                states[if update { 2 } else { usize::from(installed) }] = true;
                let (name, named) = package_name(p);
                // Flatpak can install the same app per user and system-wide.
                // Narrow columns use "flatpak·sys" rather than cutting it.
                let source = match (p["id"]["backend"].as_str(), scope_label(&p["id"]["scope"])) {
                    (Some("flatpak"), Some(scope)) => with_short(
                        &format!("flatpak ({scope})"),
                        &format!("flatpak·{}", if scope == "system" { "sys" } else { scope }),
                    ),
                    _ => value(&p["id"]["backend"]),
                };
                let version = if update && installed {
                    update_versions(p)
                } else {
                    let version = if installed {
                        &p["installed_version"]
                    } else {
                        &p["candidate_version"]
                    };
                    known_version(version.as_str()).map_or_else(|| "Unknown".into(), clean)
                };
                let marker_style: Style = match (update, installed, named) {
                    (true, _, true) => cyan_named,
                    (true, _, false) => Paint::cyan,
                    (false, true, true) => green_named,
                    (false, true, false) => Paint::green,
                    (false, false, _) => Paint::dim,
                };
                vec![
                    (format!("{marker} {name}"), marker_style),
                    (source, Paint::dim as Style),
                    (
                        version,
                        if update {
                            Paint::cyan as Style
                        } else {
                            plain as Style
                        },
                    ),
                    (value(&p["summary"]), Paint::dim as Style),
                ]
            })
            .collect::<Vec<_>>();
        if rows.is_empty() {
            let failed = data["failures"]
                .as_array()
                .is_some_and(|failures| !failures.is_empty());
            output.push_str(if failed {
                "No packages returned from checked sources."
            } else {
                "No packages found."
            });
        } else {
            output.push_str(&table(
                &["NAME", "SOURCE", "VERSION", "SUMMARY"],
                &rows,
                width,
                paint,
            ));
            let count = rows.len();
            let legend: Vec<_> = ["○ not installed", "● installed", "↑ update available"]
                .into_iter()
                .zip(states)
                .filter_map(|(entry, seen)| seen.then_some(entry))
                .collect();
            output.push_str(&format!(
                "\n\n{}{}\n{}",
                paint.bold(&format!(
                    "{count} package{}",
                    if count == 1 { "" } else { "s" }
                )),
                paint.dim(". Run `pkd info <name>` for details."),
                paint.dim(&legend.join("   "))
            ));
        }
        if let Some(failures) = data["failures"].as_array() {
            for failure in failures {
                output.push_str(&failure_line(paint, &failure_text(failure)));
            }
        }
    } else if let Some(export) = data.get("manifest_export") {
        output.push_str(&paint.green(&format!(
            "Exported {} to {}",
            match export["packages"].as_u64() {
                Some(1) => "1 package".to_string(),
                count => format!("{} packages", count.unwrap_or_default()),
            },
            value(&export["path"])
        )));
    } else if let Some(preview) = data.get("manifest_preview") {
        let rows = preview["packages"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| {
                vec![
                    (value(&entry["package"]["name"]), Paint::bold as Style),
                    (value(&entry["package"]["backend"]), Paint::dim as Style),
                    (humanize(&value(&entry["status"])), plain as Style),
                    (value(&entry["reason"]), Paint::dim as Style),
                ]
            })
            .collect::<Vec<_>>();
        output.push_str(&table(
            &["PACKAGE", "SOURCE", "STATUS", "DETAIL"],
            &rows,
            width,
            paint,
        ));
        for entry in preview["packages"].as_array().into_iter().flatten() {
            for proposed in entry["proposed_changes"].as_array().into_iter().flatten() {
                output.push_str(&format!("\n  {}", value(&proposed["detail"])));
            }
        }
    } else if let Some(report) = data.get("inspection") {
        for (label, field) in [
            ("Command", &report["command"]),
            ("Resolved", &report["resolved"]),
            ("Environment", &report["environment"]),
            ("PATH", &report["path"]),
        ] {
            output.push_str(&format!(
                "{}  {}\n",
                paint.dim(&format!("{label:>11}")),
                value(field)
            ));
        }
        if let Some(candidates) = report["candidates"].as_array() {
            for candidate in candidates {
                output.push_str(&format!(
                    "\n{} {}",
                    paint.bold(&value(&candidate["path"])),
                    paint.dim(&format!("[{}]", value(&candidate["state"])))
                ));
                if !candidate["target"].is_null() {
                    output.push_str(&format!(" → {}", value(&candidate["target"])));
                }
                if let Some(owners) = candidate["owners"].as_array() {
                    for owner in owners {
                        output.push_str(&format!("\n  {}", owner_line(owner, candidate)));
                        if let Some(packages) = owner["packages"].as_array() {
                            for package in packages {
                                output.push_str(&format!(
                                    "\n    Package: {} from {}, {}",
                                    value(&package["name"]),
                                    source_name(package["backend"].as_str().unwrap_or_default()),
                                    scope_text(&package["scope"])
                                ));
                            }
                        }
                    }
                }
            }
        }
        output.push_str(&format!(
            "\n\n{}",
            paint.dim(&value(&report["ownership_note"]))
        ));
    } else if let Some(report) = data.get("audit") {
        if let Some(groups) = report["groups"].as_array() {
            output.push_str(&paint.bold(&match groups.len() {
                0 => "No apps installed more than once.\n".to_string(),
                1 => "1 app installed more than once\n".to_string(),
                count => format!("{count} apps installed more than once\n"),
            }));
            for group in groups {
                output.push_str(&format!("\n{}\n", paint.bold(&value(&group["key"]))));
                if let Some(copies) = group["copies"].as_array() {
                    for copy in copies {
                        output.push_str(&format!(
                            "  {} from {}, {}, version {}\n",
                            value(&copy["package"]["name"]),
                            source_name(copy["package"]["backend"].as_str().unwrap_or_default()),
                            scope_text(&copy["package"]["scope"]),
                            value(&copy["installed_version"])
                        ));
                    }
                }
            }
        }
        if let Some(leftovers) = report["leftovers"].as_array() {
            output.push_str(&paint.bold(&match leftovers.len() {
                0 => "\nNo leftover files from removed packages.\n".to_string(),
                1 => "\n1 leftover file from removed packages\n".to_string(),
                count => format!("\n{count} leftover files from removed packages\n"),
            }));
            for row in leftovers {
                output.push_str(&format!(
                    "  {} ({} bytes, from {} package {})\n",
                    value(&row["path"]),
                    value(&row["size_bytes"]),
                    source_name(row["manager"].as_str().unwrap_or_default()),
                    value(&row["native_name"])
                ));
            }
        }
        output.push_str(&format!("\n{}", paint.dim(&value(&report["data_note"]))));
    } else if data.get("package").is_some() {
        let p = &data["package"];
        let (name, named) = package_name(p);
        output.push_str(&if named {
            with_dim_id(paint, &name, Paint::bold)
        } else {
            paint.bold(&name)
        });
        let description = value(&data["description"]);
        if !data["description"].is_null() && !description.trim().is_empty() {
            output.push_str(&format!("\n{description}"));
        }
        output.push_str("\n\n");
        let source = p["id"]["backend"]
            .as_str()
            .map(|backend| Value::String(source_name(backend)))
            .unwrap_or(Value::Null);
        // An up-to-date package can report the same version twice, as APT
        // does: only an update is a new build.
        let rebuild = p["update"] == "available"
            && is_rebuild(
                p["installed_version"].as_str(),
                p["candidate_version"].as_str(),
            );
        for (label, field) in [
            ("Source", &source),
            ("Reference", &p["id"]["reference"]),
            ("Architecture", &p["id"]["architecture"]),
            ("Scope", &p["id"]["scope"]),
            ("Installed", &p["installed_version"]),
            ("Available", &p["candidate_version"]),
            ("Update", &p["update"]),
            ("Homepage", &data["homepage"]),
            ("Data", &data["data"]),
            ("Dependencies", &data["dependencies"]),
        ] {
            // A missing installed version means not installed, and an empty
            // one means an unknown version. Other empty fields carry no
            // information and are left out.
            let text = if label == "Installed" && field.is_null() {
                "no".into()
            } else if label == "Installed" && field == "" {
                "yes".into()
            } else if field.is_null()
                || field == ""
                || field.as_array().is_some_and(Vec::is_empty)
                || (label == "Update" && field == "unknown")
            {
                continue;
            } else if label == "Scope" {
                scope_text(field)
            } else if label == "Data" {
                // The folder an installed app keeps its settings and files in.
                let size = field["bytes"]
                    .as_u64()
                    .map(|bytes| format!(" ({})", pkgdeck_core::disk::size(bytes)))
                    .unwrap_or_default();
                format!("{}{size}", value(&field["shown"]))
            } else if label == "Update" && field == "current" {
                "up to date".into()
            } else if label == "Available" && rebuild {
                "new build".into()
            } else if label == "Update" {
                // "unknown" is left out and "current" is handled above, so
                // this is an available update.
                paint.cyan(&match known_version(p["candidate_version"].as_str()) {
                    Some(_) if rebuild => "available (new build)".into(),
                    Some(version) => format!("available ({})", clean(version)),
                    None => "available".into(),
                })
            } else {
                value(field)
            };
            output.push_str(&format!("{}  {text}\n", paint.dim(&format!("{label:>12}"))));
        }
    } else if let Some(repositories) = data["repositories"].as_array() {
        let rows = repositories
            .iter()
            .map(|r| {
                let enabled = r["enabled"] == true;
                vec![
                    (
                        format!("{} {}", if enabled { "●" } else { "○" }, value(&r["title"])),
                        if enabled {
                            plain as Style
                        } else {
                            Paint::dim as Style
                        },
                    ),
                    (value(&r["backend"]), Paint::dim as Style),
                    (
                        scope_label(&r["scope"]).map_or_else(|| value(&r["scope"]), str::to_string),
                        Paint::dim as Style,
                    ),
                    (value(&r["url"]), Paint::dim as Style),
                ]
            })
            .collect::<Vec<_>>();
        output.push_str(&table(
            &["REPOSITORY", "SOURCE", "SCOPE", "URL"],
            &rows,
            width,
            paint,
        ));
        if let Some(errors) = data["errors"].as_array() {
            for error in errors {
                output.push_str(&failure_line(paint, &value(error)));
            }
        }
    } else if let Some(sources) = data["sources"].as_array() {
        // Usable sources first; the rest explain why they are unavailable.
        let available = |s: &&Value| value(&s["availability"]) == "available";
        let rows = sources
            .iter()
            .filter(available)
            .chain(sources.iter().filter(|s| !available(s)))
            .map(|s| {
                let (status, detail) = match s["availability"].get("Err") {
                    // The check itself failed: say why in one sentence.
                    Some(error) => (
                        "failed".to_string(),
                        source_check_text(s["backend"].as_str().unwrap_or_default(), error),
                    ),
                    None => {
                        let availability = value(&s["availability"]);
                        match availability.split_once(": ") {
                            Some((status, reason)) => (status.to_string(), reason.to_string()),
                            None => (availability.clone(), value(&s["capabilities"])),
                        }
                    }
                };
                let available = status == "available";
                vec![
                    (
                        value(&s["backend"]),
                        if available {
                            Paint::bold as Style
                        } else {
                            Paint::dim as Style
                        },
                    ),
                    (
                        status,
                        if available {
                            Paint::green as Style
                        } else {
                            Paint::dim as Style
                        },
                    ),
                    (detail, Paint::dim as Style),
                ]
            })
            .collect::<Vec<_>>();
        output.push_str(&table_with_notes(
            &["SOURCE", "STATUS", "DETAILS"],
            &rows,
            width,
            paint,
        ));
    } else if let Some(operations) = data["operations"].as_array() {
        // `pkd update` refreshed first.
        let refreshed = data["refresh"]["operations"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        for item in refreshed.iter().chain(operations) {
            let op: Operation =
                serde_json::from_value(item["operation"].clone()).expect("typed operation");
            let error = item["result"].get("Err").map(|error| {
                item["message"]
                    .as_str()
                    .map_or_else(|| error_text(error), str::to_string)
            });
            let deferred = item["result"]["Ok"]["cancellation_deferred"] == true;
            let skipped = item["skipped"] == true;
            output.push_str(&result_line(
                &op,
                error.as_deref(),
                skipped,
                deferred,
                color,
            ));
            output.push('\n');
        }
        if !refreshed.is_empty() || !operations.is_empty() {
            output.push('\n');
        }
        output.push_str(&operations_summary(data, color));
    } else if data["error"] == "confirmation_declined" {
        output.push_str(&paint.dim(&value(&data["message"])));
    } else {
        output.push_str(&format!(
            "{} {}",
            paint.red("✗"),
            value(data.get("message").unwrap_or(&data["error"]))
        ));
        if let Some(matches) = data["error"]["Ambiguous"].as_array() {
            // Each match with the flags that pick it: --from, plus --arch or
            // --scope when the same source has more than one match.
            let flags: Vec<_> = matches
                .iter()
                .map(|id| {
                    let same: Vec<_> = matches
                        .iter()
                        .filter(|other| other["backend"] == id["backend"])
                        .collect();
                    let mut flags = vec![format!("--from {}", value(&id["backend"]))];
                    if same
                        .iter()
                        .any(|other| other["architecture"] != id["architecture"])
                    {
                        flags.push(format!("--arch {}", value(&id["architecture"])));
                    }
                    let scope = scope_label(&id["scope"]);
                    if scope.is_some()
                        && same
                            .iter()
                            .any(|other| scope_label(&other["scope"]) != scope)
                    {
                        flags.push(format!("--scope {}", scope.unwrap_or_default()));
                    }
                    flags.join(" ")
                })
                .collect();
            let width = flags.iter().map(|flag| flag.width()).max().unwrap_or(0);
            for (id, flag) in matches.iter().zip(flags) {
                // Flags can't tell apart matches that differ only by
                // reference, such as two Flatpak branches. The reference
                // selects the exact one, so show it in place of the name.
                let twin = matches.iter().any(|other| {
                    other != id
                        && other["backend"] == id["backend"]
                        && other["architecture"] == id["architecture"]
                        && scope_label(&other["scope"]) == scope_label(&id["scope"])
                });
                let name = match id["reference"].as_str() {
                    Some(reference) if twin && !reference.is_empty() => clean(reference),
                    _ => value(&id["name"]),
                };
                let mut parts = vec![name];
                if matches!(
                    id["backend"].as_str(),
                    Some("apt" | "dnf" | "pacman" | "zypper")
                ) {
                    parts.push(value(&id["architecture"]));
                }
                parts.extend(scope_label(&id["scope"]).map(str::to_string));
                output.push_str(&format!(
                    "\n  {}{}  {}",
                    paint.bold(&flag),
                    " ".repeat(width - flag.width()),
                    parts.join(", ")
                ));
            }
        }
    }
    if data.get("inspection").is_some() || data.get("audit").is_some() {
        if let Some(failures) = data["failures"].as_array() {
            for failure in failures {
                output.push_str(&failure_line(paint, &failure_text(failure)));
            }
        }
    }
    output.trim_end().to_string()
}

#[cfg(test)]
#[path = "presentation_tests.rs"]
mod tests;
