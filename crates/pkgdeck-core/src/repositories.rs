//! Repository identities and native operations; no shell commands or trust bypasses.
use crate::{
    backends::Transport,
    engine::EngineError,
    package::Scope,
    process::{Cancellation, Completion, ExecutionError},
};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fmt,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Repository {
    pub backend: String,
    pub name: String,
    pub title: String,
    pub url: String,
    pub scope: Scope,
    pub enabled: bool,
    pub priority: Option<i32>,
}
#[derive(Default, Serialize)]
pub struct Report {
    pub repositories: Vec<Repository>,
    pub errors: Vec<Problem>,
    pub features: Features,
}
/// A source or a file PkgDeck couldn't list repositories from. It keeps
/// the source and the error apart, so each reader words it in its own way.
/// The JSON and `Display` show one line, such as "Flatpak (User): …".
#[derive(Clone, Debug)]
pub struct Problem {
    /// The source, such as "flatpak", "fwupd", "dnf", "zypper" or "apt".
    pub backend: String,
    pub scope: Scope,
    /// The file PkgDeck couldn't read, when the problem is one file.
    pub file: Option<PathBuf>,
    pub error: EngineError,
}
impl Problem {
    fn new(backend: &str, scope: Scope, error: EngineError) -> Self {
        Self {
            backend: backend.into(),
            scope,
            file: None,
            error,
        }
    }
    fn io(backend: &str, file: Option<&Path>, error: &std::io::Error) -> Self {
        Self {
            file: file.map(Path::to_path_buf),
            ..Self::new(
                backend,
                Scope::System,
                EngineError::Execution(ExecutionError::Io(error.to_string())),
            )
        }
    }
}
impl fmt::Display for Problem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let error = match &self.error {
            // "repositories" is a part of PkgDeck, not a source to name.
            EngineError::InvalidResponse { reason, .. } => {
                format!("couldn't read the list of repositories: {reason}")
            }
            error => error.to_string(),
        };
        match (self.backend.as_str(), &self.file, &self.scope) {
            ("apt", Some(file), _) => write!(formatter, "APT {}: {error}", file.display()),
            ("apt", None, _) => write!(formatter, "APT: {error}"),
            ("flatpak", _, Scope::System) => write!(formatter, "Flatpak (System): {error}"),
            ("flatpak", _, _) => write!(formatter, "Flatpak (User): {error}"),
            ("fwupd", _, _) => write!(formatter, "Firmware: {error}"),
            (_, Some(file), _) => write!(formatter, "{}: {error}", file.display()),
            (backend, None, _) => write!(formatter, "{backend}: {error}"),
        }
    }
}
impl Serialize for Problem {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}
#[derive(Default, Serialize)]
pub struct Features {
    pub flatpak_user: bool,
    pub flatpak_system: bool,
    pub apt_editor: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Change {
    Add { url: String },
    Remove,
    SetEnabled { enabled: bool },
    SetPriority { priority: i32 },
    OpenEditor,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Action {
    pub backend: String,
    pub name: String,
    pub scope: Scope,
    #[serde(flatten)]
    pub change: Change,
}
fn invalid(message: impl ToString) -> EngineError {
    EngineError::InvalidResponse {
        backend: "repositories".into(),
        reason: message.to_string(),
    }
}
fn output(result: Result<Completion, ExecutionError>) -> Result<Vec<u8>, EngineError> {
    let result = result?;
    if result.code != Some(0) {
        return Err(ExecutionError::Failed(result).into());
    }
    if result.truncated {
        return Err(invalid("repository metadata exceeded output limit"));
    }
    Ok(result.stdout)
}
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn system(scope: &Scope) -> Result<bool, EngineError> {
    match scope {
        Scope::System => Ok(true),
        Scope::User { uid } if *uid == rustix::process::getuid().as_raw() => Ok(false),
        _ => Err(invalid("foreign installation scope")),
    }
}
pub fn parse_action(text: &str) -> Result<Action, EngineError> {
    let mut value: serde_json::Value = serde_json::from_str(text).map_err(invalid)?;
    if value["scope"] == "user" {
        value["scope"] = serde_json::to_value(Scope::User {
            uid: rustix::process::getuid().as_raw(),
        })
        .map_err(invalid)?;
    }
    serde_json::from_value(value).map_err(invalid)
}
impl Action {
    pub fn label(&self) -> String {
        let scope = match self.scope {
            Scope::System => "System",
            _ => "User",
        };
        let change = match &self.change {
            Change::Add { url } => format!("Add repository from {url}"),
            Change::Remove => "Remove repository".into(),
            Change::SetEnabled { enabled } => if *enabled {
                "Enable repository"
            } else {
                "Disable repository"
            }
            .into(),
            Change::SetPriority { priority } => format!("Set repository priority to {priority}"),
            Change::OpenEditor => "Open Software Sources".into(),
        };
        format!("{change}\n{}, {}, {scope}", self.backend, self.name)
    }
    pub fn validate(&self) -> Result<(), EngineError> {
        self.plan().map(drop)
    }
    /// What an accepted change runs. Validation and execution share it, so
    /// only a change that passed validation can ever run.
    fn plan(&self) -> Result<Plan, EngineError> {
        system(&self.scope)?;
        if !valid_name(&self.name) {
            return Err(invalid("invalid repository name"));
        }
        let name = self.name.as_str();
        let flatpak = |args: &[&str]| Ok(Plan::Flatpak(args.iter().map(Into::into).collect()));
        match (&*self.backend, &self.change) {
            ("flatpak", Change::Add { url })
                if url.starts_with("https://")
                    && url.ends_with(".flatpakrepo")
                    && !url.chars().any(char::is_whitespace) =>
            {
                flatpak(&["remote-add", "--from", name, url])
            }
            ("flatpak", Change::Remove) => flatpak(&["remote-delete", name]),
            ("flatpak", Change::SetEnabled { enabled }) => {
                let flag = if *enabled { "--enable" } else { "--disable" };
                flatpak(&["remote-modify", flag, name])
            }
            ("flatpak", Change::SetPriority { priority }) if (0..=9999).contains(priority) => {
                flatpak(&["remote-modify", &format!("--prio={priority}"), name])
            }
            ("fwupd", Change::SetEnabled { enabled }) if self.scope == Scope::System => {
                Ok(Plan::Firmware { enabled: *enabled })
            }
            ("apt", Change::OpenEditor) if self.scope == Scope::System => Ok(Plan::Editor),
            _ => Err(invalid("unsupported repository change or invalid value")),
        }
    }
}
enum Plan {
    Editor,
    Firmware { enabled: bool },
    Flatpak(Vec<OsString>),
}
pub fn apply(
    transport: &impl Transport,
    action: &Action,
    cancel: &Cancellation,
) -> Result<(), EngineError> {
    let plan = action.plan()?;
    if cancel.requested() {
        return Err(EngineError::Cancelled);
    }
    match plan {
        Plan::Editor => transport.repository_editor()?,
        Plan::Firmware { enabled } => {
            let enabled = if enabled { "true" } else { "false" };
            let args = [
                "--assume-yes",
                "modify-remote",
                &action.name,
                "Enabled",
                enabled,
            ];
            let args = args.map(Into::into);
            output(transport.system_manager("fwupdmgr", &args, cancel, true))?;
        }
        Plan::Flatpak(change) => {
            let system = system(&action.scope)?;
            let scope = if system { "--system" } else { "--user" };
            let mut args: Vec<OsString> = vec![scope.into(), "--noninteractive".into()];
            args.extend(change);
            output(transport.flatpak(&args, cancel, true, system))?;
        }
    }
    Ok(())
}
fn flatpak(
    transport: &impl Transport,
    scope: Scope,
    cancel: &Cancellation,
) -> Result<Vec<Repository>, EngineError> {
    let prefix = if system(&scope)? {
        "--system"
    } else {
        "--user"
    };
    let bytes = output(
        transport.flatpak(
            &[
                prefix,
                "remotes",
                "--show-disabled",
                "--columns=name,title,url,priority,options",
            ]
            .map(Into::into),
            cancel,
            false,
            system(&scope)?,
        ),
    )?;
    let text = String::from_utf8(bytes).map_err(invalid)?;
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let fields: Vec<_> = line.split('\t').collect();
            if !(4..=5).contains(&fields.len()) || !valid_name(fields[0]) {
                return Err(invalid("invalid Flatpak repository metadata"));
            }
            Ok(Repository {
                backend: "flatpak".into(),
                name: fields[0].into(),
                title: fields[1].into(),
                url: fields[2].into(),
                scope: scope.clone(),
                priority: Some(fields[3].parse().map_err(invalid)?),
                enabled: !fields
                    .get(4)
                    .unwrap_or(&"")
                    .split(',')
                    .any(|s| s.trim() == "disabled"),
            })
        })
        .collect()
}
fn firmware(
    transport: &impl Transport,
    cancel: &Cancellation,
) -> Result<Vec<Repository>, EngineError> {
    let bytes = output(transport.system_manager(
        "fwupdmgr",
        &["--json".into(), "get-remotes".into()],
        cancel,
        false,
    ))?;
    let value = serde_json::Deserializer::from_slice(&bytes)
        .into_iter::<serde_json::Value>()
        .next()
        .ok_or_else(|| invalid("empty firmware response"))?
        .map_err(invalid)?;
    value["Remotes"]
        .as_array()
        .ok_or_else(|| invalid("missing firmware remotes"))?
        .iter()
        .map(|remote| {
            let name = remote["Id"]
                .as_str()
                .filter(|name| valid_name(name))
                .ok_or_else(|| invalid("invalid firmware remote ID"))?;
            Ok(Repository {
                backend: "fwupd".into(),
                name: name.into(),
                title: remote["Title"].as_str().unwrap_or(name).into(),
                url: remote["MetadataUri"].as_str().unwrap_or("").into(),
                scope: Scope::System,
                enabled: remote["Enabled"]
                    .as_bool()
                    .ok_or_else(|| invalid("missing firmware remote enabled state"))?,
                priority: None,
            })
        })
        .collect()
}
/// The host part of an APT URI, without scheme, credentials, or path:
/// `http://user:secret@archive.ubuntu.com/ubuntu/` → `archive.ubuntu.com`.
/// URIs without a host (`file:/srv/repo`, `cdrom:[…]/`) are kept whole.
fn apt_host(uri: &str) -> &str {
    let Some((_, rest)) = uri.split_once("://") else {
        return uri;
    };
    let authority = rest.split('/').next().unwrap_or(rest);
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if host.is_empty() {
        uri
    } else {
        host
    }
}
/// A readable APT repository name: its hosts and suites, such as
/// `archive.ubuntu.com · resolute, resolute-updates`. The URL stays in its
/// own field.
pub fn apt_title<'a>(uris: impl IntoIterator<Item = &'a str>, suites: &[&str]) -> String {
    let mut hosts: Vec<&str> = Vec::new();
    for host in uris.into_iter().map(apt_host) {
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    let hosts = hosts.join(", ");
    if suites.is_empty() {
        hosts
    } else {
        format!("{hosts} · {}", suites.join(", "))
    }
}
/// `deb [arch=amd64] https://host/path suite comp…` → (URI, suite).
fn apt_line(value: &str) -> Option<(&str, Option<&str>)> {
    let mut tokens = value.split_whitespace().skip(1).peekable();
    if tokens.peek().is_some_and(|token| token.starts_with('[')) {
        for token in tokens.by_ref() {
            if token.ends_with(']') {
                break;
            }
        }
    }
    let uri = tokens.next()?;
    Some((uri, tokens.next()))
}
pub fn list(transport: &impl Transport, root: &Path, cancel: &Cancellation) -> Report {
    list_selected(transport, root, cancel, &[], None)
}
pub fn list_selected(
    transport: &impl Transport,
    root: &Path,
    cancel: &Cancellation,
    backends: &[String],
    scope: Option<&Scope>,
) -> Report {
    list_selected_with_paths(transport, root, cancel, backends, scope, |path| {
        crate::host::Host::current().filesystem_path(path)
    })
}

fn list_selected_with_paths(
    transport: &impl Transport,
    root: &Path,
    cancel: &Cancellation,
    backends: &[String],
    scope: Option<&Scope>,
    filesystem_path: impl Fn(&Path) -> PathBuf,
) -> Report {
    let mut report = Report::default();
    let allowed = |backend: &str, candidate: &Scope| {
        (backends.is_empty() || backends.iter().any(|b| b == backend))
            && scope.is_none_or(|s| s == candidate)
    };
    for (backend, installation) in [
        (
            "flatpak",
            Scope::User {
                uid: rustix::process::getuid().as_raw(),
            },
        ),
        ("flatpak", Scope::System),
        ("fwupd", Scope::System),
    ] {
        if !allowed(backend, &installation) {
            continue;
        }
        let result = if backend == "flatpak" {
            flatpak(transport, installation.clone(), cancel)
        } else {
            firmware(transport, cancel)
        };
        match result {
            Ok(rows) => {
                if backend == "flatpak" {
                    if installation == Scope::System {
                        report.features.flatpak_system = transport.system_flatpak_writable();
                    } else {
                        report.features.flatpak_user = true;
                    }
                }
                report.repositories.extend(rows);
            }
            Err(EngineError::Execution(ExecutionError::Disabled(_))) => (),
            Err(error) => report
                .errors
                .push(Problem::new(backend, installation, error)),
        }
    }
    for (backend, directory) in [("dnf", "etc/yum.repos.d"), ("zypper", "etc/zypp/repos.d")] {
        if !allowed(backend, &Scope::System) {
            continue;
        }
        let directory = root.join(directory);
        let directory = if root == Path::new("/") {
            filesystem_path(&directory)
        } else {
            directory
        };
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                report.errors.push(Problem::io(backend, None, &error));
                continue;
            }
        };
        for file in entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "repo"))
        {
            let text = match std::fs::read_to_string(&file) {
                Ok(text) => text,
                Err(error) => {
                    report
                        .errors
                        .push(Problem::io(backend, Some(&file), &error));
                    continue;
                }
            };
            let mut current: Option<Repository> = None;
            for line in text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with(['#', ';']))
            {
                if let Some(name) = line
                    .strip_prefix('[')
                    .and_then(|line| line.strip_suffix(']'))
                {
                    if let Some(row) = current.take() {
                        report.repositories.push(row);
                    }
                    if name.is_empty()
                        || name.starts_with('-')
                        || !name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-:".contains(&b))
                    {
                        continue;
                    }
                    current = Some(Repository {
                        backend: backend.into(),
                        name: name.into(),
                        title: name.into(),
                        url: String::new(),
                        scope: Scope::System,
                        enabled: true,
                        priority: None,
                    });
                } else if let (Some(row), Some((key, value))) =
                    (current.as_mut(), line.split_once('='))
                {
                    match key.trim() {
                        "name" => row.title = value.trim().into(),
                        "baseurl" | "mirrorlist" | "metalink" if row.url.is_empty() => {
                            row.url = value.trim().into()
                        }
                        "enabled" => row.enabled = value.trim() != "0",
                        _ => {}
                    }
                }
            }
            if let Some(row) = current {
                report.repositories.push(row);
            }
        }
    }
    if !allowed("apt", &Scope::System) {
        return report;
    }
    report.features.apt_editor = transport.repository_editor_available();
    let apt = root.join("etc/apt");
    let apt = if root == Path::new("/") {
        filesystem_path(&apt)
    } else {
        apt
    };
    let mut files = vec![apt.join("sources.list")];
    let entries = std::fs::read_dir(apt.join("sources.list.d")).and_then(|entries| {
        entries
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<std::io::Result<Vec<_>>>()
    });
    match entries {
        Ok(entries) => files.extend(entries),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => report.errors.push(Problem::io("apt", None, &error)),
    }
    files.sort();
    for file in files {
        if !file
            .extension()
            .is_some_and(|ext| ext == "sources" || ext == "list")
        {
            continue;
        }
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                report.errors.push(Problem::io("apt", Some(&file), &error));
                continue;
            }
        };
        if file.extension().is_some_and(|e| e == "sources") {
            for (index, stanza) in text.split("\n\n").enumerate() {
                let field = |name: &str| {
                    stanza
                        .lines()
                        .find_map(|line| line.strip_prefix(name))
                        .unwrap_or("")
                        .trim()
                };
                let uris = field("URIs:");
                if uris.is_empty() {
                    continue;
                }
                let suites: Vec<&str> = field("Suites:").split_whitespace().collect();
                report.repositories.push(Repository {
                    backend: "apt".into(),
                    name: format!("{}:{index}", file.display()),
                    title: apt_title(uris.split_whitespace(), &suites),
                    url: uris.into(),
                    scope: Scope::System,
                    enabled: field("Enabled:") != "no",
                    priority: None,
                });
            }
        } else {
            for (index, line) in text.lines().enumerate() {
                let line = line.trim();
                let enabled = !line.starts_with('#');
                let value = line.trim_start_matches('#').trim();
                if !value.starts_with("deb ") && !value.starts_with("deb-src ") {
                    continue;
                }
                let (title, url) = match apt_line(value) {
                    Some((uri, suite)) => (apt_title([uri], suite.as_slice()), uri.to_string()),
                    None => (value.to_string(), value.to_string()),
                };
                report.repositories.push(Repository {
                    backend: "apt".into(),
                    name: format!("{}:{index}", file.display()),
                    title,
                    url,
                    scope: Scope::System,
                    enabled,
                    priority: None,
                });
            }
        }
    }
    report
}

#[cfg(test)]
mod repository_file_tests {
    use super::*;
    use crate::{
        backends::NativeTransport,
        host::{Authorization, Host},
    };
    #[test]
    fn a_problem_reads_as_one_line_naming_where() {
        let problem = |backend: &str, scope: Scope, file: Option<&str>| Problem {
            backend: backend.into(),
            scope,
            file: file.map(Into::into),
            error: EngineError::Execution(ExecutionError::Io("denied".into())),
        };
        let user = Scope::User { uid: 1000 };
        let dnf_file = Some("/etc/yum.repos.d/a.repo");
        let apt_file = Some("/etc/apt/sources.list");
        for (problem, line) in [
            (problem("flatpak", user, None), "Flatpak (User): denied"),
            (
                problem("flatpak", Scope::System, None),
                "Flatpak (System): denied",
            ),
            (problem("fwupd", Scope::System, None), "Firmware: denied"),
            (problem("dnf", Scope::System, None), "dnf: denied"),
            (
                problem("dnf", Scope::System, dnf_file),
                "/etc/yum.repos.d/a.repo: denied",
            ),
            (problem("apt", Scope::System, None), "APT: denied"),
            (
                problem("apt", Scope::System, apt_file),
                "APT /etc/apt/sources.list: denied",
            ),
            (
                Problem {
                    error: invalid("expected value"),
                    ..problem("fwupd", Scope::System, None)
                },
                "Firmware: couldn't read the list of repositories: expected value",
            ),
        ] {
            assert_eq!(problem.to_string(), line);
            assert_eq!(
                serde_json::to_value(&problem).unwrap(),
                serde_json::json!(line)
            );
        }
    }
    #[test]
    fn failed_or_cut_command_output_and_bad_flatpak_rows_are_errors() {
        let completion = |code, truncated| Completion {
            code: Some(code),
            signal: None,
            stdout: b"partial".to_vec(),
            stderr: vec![],
            truncated,
            cancellation_deferred: false,
        };
        assert!(matches!(
            output(Ok(completion(1, false))),
            Err(EngineError::Execution(ExecutionError::Failed(result))) if result.code == Some(1)
        ));
        assert!(matches!(
            output(Ok(completion(0, true))),
            Err(EngineError::InvalidResponse { reason, .. }) if reason.contains("output limit")
        ));
        let root = std::env::temp_dir().join(format!("pkgdeck-repos-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let flatpak = root.join("flatpak");
        crate::test_support::write_executable(&flatpak, "#!/bin/sh\necho 'not a remote row'\n")
            .unwrap();
        let transport = NativeTransport {
            host: Host::new(
                crate::host::Runtime::Native,
                [(OsString::from("PATH"), root.as_os_str().to_owned())].into(),
            ),
            authorization: Authorization::Polkit,
        };
        let user = Scope::User {
            uid: rustix::process::getuid().as_raw(),
        };
        let report = list_selected(
            &transport,
            &root,
            &Cancellation::default(),
            &["flatpak".into()],
            Some(&user),
        );
        assert!(report.repositories.is_empty());
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(report.errors[0].to_string().starts_with("Flatpak (User): "));
        assert!(report.errors[0]
            .to_string()
            .contains("invalid Flatpak repository metadata"));
        assert_eq!(report.errors[0].backend, "flatpak");
        assert_eq!(report.errors[0].scope, user);
        std::fs::remove_dir_all(root).unwrap();
        let system = parse_action(
            r#"{"backend":"fwupd","name":"lvfs","scope":"system","action":"set_enabled","enabled":false}"#,
        )
        .unwrap();
        assert_eq!(system.scope, Scope::System);
        assert!(system.validate().is_ok());
        assert_eq!(system.label(), "Disable repository\nfwupd, lvfs, System");
        let user_firmware = Action {
            scope: user.clone(),
            ..system
        };
        assert_eq!(
            user_firmware.label(),
            "Disable repository\nfwupd, lvfs, User"
        );
        assert!(user_firmware.validate().is_err());
        let user_apt = Action {
            backend: "apt".into(),
            name: "sources".into(),
            scope: user,
            change: Change::OpenEditor,
        };
        assert!(user_apt.validate().is_err());
        assert!(Action {
            scope: Scope::System,
            ..user_apt
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn flatpak_checks_the_name_and_number_of_columns_independently() {
        let root =
            std::env::temp_dir().join(format!("pkgdeck-repos-columns-{}", std::process::id()));
        std::fs::create_dir(&root).expect("create a private command directory");
        let program = root.join("flatpak");
        let transport = NativeTransport {
            host: Host::new(
                crate::host::Runtime::Native,
                [(OsString::from("PATH"), root.as_os_str().to_owned())].into(),
            ),
            authorization: Authorization::Polkit,
        };
        let user = Scope::User {
            uid: rustix::process::getuid().as_raw(),
        };
        let cancel = Cancellation::default();
        for (content, error) in [
            ("safe\\tTitle\\thttps://example.invalid/repo\\t1", false),
            (
                "unsafe name\\tTitle\\thttps://example.invalid/repo\\t1",
                true,
            ),
            ("safe", true),
        ] {
            crate::test_support::write_executable(
                &program,
                format!("#!/bin/sh\nprintf '{content}\\n'\n"),
            )
            .expect("write a fake Flatpak remote listing");
            let output = flatpak(&transport, user.clone(), &cancel);
            assert_eq!(output.is_err(), error, "remote row {content}");
            if let Ok(rows) = output {
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].name, "safe");
                assert_eq!(rows[0].scope, user);
            }
        }
        std::fs::remove_dir_all(root).expect("remove the private command directory");
    }

    #[test]
    fn lists_synthetic_dnf_sections() {
        let root = std::env::temp_dir().join(format!("pkgdeck-repos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let directory = root.join("etc/yum.repos.d");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("synthetic.repo"),
            concat!(
                "[]\nenabled=1\n[-invalid]\nenabled=1\n",
                "[synthetic]\nname=Synthetic repo\nbaseurl=https://example.invalid/repo\n",
                "mirrorlist=https://example.invalid/secondary\nenabled=0\n",
                "\n  # enabled=1\n  ;baseurl=https://example.invalid/comment\n",
            ),
        )
        .unwrap();
        let transport = NativeTransport {
            host: Host::current(),
            authorization: Authorization::Polkit,
        };
        let report = list_selected(
            &transport,
            &root,
            &Cancellation::default(),
            &["dnf".into()],
            None,
        );
        assert!(report.errors.is_empty());
        assert_eq!(report.repositories.len(), 1);
        assert_eq!(report.repositories[0].title, "Synthetic repo");
        assert_eq!(report.repositories[0].url, "https://example.invalid/repo");
        assert!(!report.repositories[0].enabled);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn zypper_repository_listing_skips_invalid_sections_and_honors_scope() {
        let root = std::env::temp_dir().join(format!("pkgdeck-zypp-repos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let directory = root.join("etc/zypp/repos.d");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("synthetic.repo"), "# synthetic\n[vendor:one]\nname=First repo\nbaseurl=https://example.invalid/one\nenabled=1\n[bad name]\nbaseurl=https://example.invalid/bad\n[two]\nmetalink=https://example.invalid/meta\nenabled=0\n").unwrap();
        // A file with no sections adds nothing.
        std::fs::write(directory.join("comments.repo"), "# no sections\n").unwrap();
        std::fs::write(
            directory.join("ignored.txt"),
            "[ignored]\nbaseurl=https://example.invalid/ignored\n",
        )
        .unwrap();
        let transport = NativeTransport {
            host: Host::current(),
            authorization: Authorization::Polkit,
        };
        let report = list_selected(
            &transport,
            &root,
            &Cancellation::default(),
            &["zypper".into()],
            Some(&Scope::System),
        );
        assert!(report.errors.is_empty());
        assert_eq!(report.repositories.len(), 2);
        assert_eq!(report.repositories[0].name, "vendor:one");
        assert_eq!(report.repositories[0].title, "First repo");
        assert_eq!(report.repositories[1].url, "https://example.invalid/meta");
        assert!(!report.repositories[1].enabled);
        let user = Scope::User {
            uid: rustix::process::getuid().as_raw(),
        };
        assert!(list_selected(
            &transport,
            &root,
            &Cancellation::default(),
            &["zypper".into()],
            Some(&user)
        )
        .repositories
        .is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn apt_repositories_are_named_by_host_and_suites() {
        assert_eq!(
            apt_title(
                ["http://archive.ubuntu.com/ubuntu/"],
                &["resolute", "resolute-updates", "resolute-backports"]
            ),
            "archive.ubuntu.com · resolute, resolute-updates, resolute-backports"
        );
        assert_eq!(
            apt_title(
                [
                    "https://user:secret@mirror.example/debian",
                    "https://mirror.example/debian-extra",
                    "file:/srv/repo"
                ],
                &[]
            ),
            "mirror.example, file:/srv/repo"
        );
        assert_eq!(
            apt_title(["https:///broken"], &["x"]),
            "https:///broken · x"
        );
        assert_eq!(
            apt_line("deb [arch=amd64 signed-by=/k.gpg] https://host/repo stable main"),
            Some(("https://host/repo", Some("stable")))
        );
        assert_eq!(
            apt_line("deb https://host/repo"),
            Some(("https://host/repo", None))
        );
        assert_eq!(apt_line("deb [arch=amd64]"), None);
        let root = std::env::temp_dir().join(format!("pkgdeck-apt-titles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("etc/apt/sources.list.d")).unwrap();
        std::fs::write(
            root.join("etc/apt/sources.list"),
            "deb [arch=amd64] http://archive.ubuntu.com/ubuntu/ resolute main\ndeb [broken\n# deb https://mirror.example/disabled stable main\n",
        )
        .unwrap();
        std::fs::write(
            root.join("etc/apt/sources.list.d/ubuntu.sources"),
            "Types: deb\nURIs: http://archive.ubuntu.com/ubuntu/\nSuites: resolute resolute-updates\nComponents: main\n",
        )
        .unwrap();
        let transport = NativeTransport {
            host: Host::current(),
            authorization: Authorization::Polkit,
        };
        let report = list_selected(
            &transport,
            &root,
            &Cancellation::default(),
            &["apt".into()],
            None,
        );
        let rows: Vec<_> = report
            .repositories
            .iter()
            .map(|r| (r.title.as_str(), r.url.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "archive.ubuntu.com · resolute",
                    "http://archive.ubuntu.com/ubuntu/"
                ),
                ("deb [broken", "deb [broken"),
                ("mirror.example · stable", "https://mirror.example/disabled"),
                (
                    "archive.ubuntu.com · resolute, resolute-updates",
                    "http://archive.ubuntu.com/ubuntu/"
                ),
            ]
        );
        assert_eq!(
            report
                .repositories
                .iter()
                .map(|row| row.enabled)
                .collect::<Vec<_>>(),
            [true, true, false, true]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn package_source_listing_redirects_only_the_system_root() {
        let root = std::env::temp_dir().join(format!("pkgdeck-repos-route-{}", std::process::id()));
        std::fs::create_dir_all(root.join("etc/yum.repos.d")).expect("create the fake system tree");
        std::fs::write(
            root.join("etc/yum.repos.d/example.repo"),
            "[example-dnf]\nenabled=1\n",
        )
        .expect("write a DNF source");
        std::fs::create_dir(root.join("etc/apt")).expect("create the fake APT folder");
        let transport = NativeTransport {
            host: Host::new(
                crate::host::Runtime::Native,
                [(OsString::from("PATH"), root.as_os_str().to_owned())].into(),
            ),
            authorization: Authorization::Polkit,
        };
        let backends = ["dnf".into(), "apt".into()];
        let cancel = Cancellation::default();
        let seen = std::cell::RefCell::new(Vec::new());
        let redirect = |path: &Path| {
            seen.borrow_mut().push(path.to_owned());
            root.join(path.strip_prefix("/").expect("an absolute system path"))
        };
        // The missing sources.list and sources.list.d are both optional.
        let local = list_selected_with_paths(&transport, &root, &cancel, &backends, None, redirect);
        assert!(seen.borrow().is_empty());
        assert!(local.errors.is_empty());
        assert_eq!(
            local
                .repositories
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["example-dnf"]
        );
        let system = list_selected_with_paths(
            &transport,
            Path::new("/"),
            &cancel,
            &backends,
            None,
            redirect,
        );
        assert_eq!(
            *seen.borrow(),
            [PathBuf::from("/etc/yum.repos.d"), PathBuf::from("/etc/apt")]
        );
        assert!(system.errors.is_empty());
        assert_eq!(
            system
                .repositories
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["example-dnf"]
        );
        std::fs::remove_dir_all(root).expect("remove the fake system tree");
    }
    #[test]
    fn repository_inventory_reports_unreadable_definitions_without_hiding_valid_ones() {
        let root =
            std::env::temp_dir().join(format!("pkgdeck-broken-repos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dnf = root.join("etc/yum.repos.d");
        std::fs::create_dir_all(&dnf).unwrap();
        std::fs::write(dnf.join("broken.repo"), [0xff, 0xfe]).unwrap();
        std::fs::write(
            dnf.join("valid.repo"),
            "[valid]\nname=Valid\nbaseurl=https://example.invalid/repo\nunknown=ignored\n",
        )
        .unwrap();
        let transport = NativeTransport {
            host: Host::current(),
            authorization: Authorization::Polkit,
        };
        let cancel = Cancellation::default();
        let report = list_selected(&transport, &root, &cancel, &["dnf".into()], None);
        assert_eq!(report.repositories.len(), 1);
        assert_eq!(report.repositories[0].name, "valid");
        assert_eq!(report.errors.len(), 1);
        // The problem names the file, so its line can say which one.
        assert_eq!(report.errors[0].backend, "dnf");
        assert_eq!(report.errors[0].file, Some(dnf.join("broken.repo")));
        assert!(report.errors[0]
            .to_string()
            .starts_with(&format!("{}: ", dnf.join("broken.repo").display())));
        std::fs::remove_dir_all(&dnf).unwrap();
        std::fs::write(&dnf, b"not a directory").unwrap();
        let report = list_selected(&transport, &root, &cancel, &["dnf".into()], None);
        assert!(report.repositories.is_empty());
        assert_eq!(report.errors.len(), 1);
        // A folder that can't be listed is no single file.
        assert_eq!(report.errors[0].file, None);
        assert!(report.errors[0].to_string().starts_with("dnf: "));
        // APT names its unreadable list the same way.
        let lists = root.join("etc/apt/sources.list.d");
        std::fs::create_dir_all(&lists).unwrap();
        std::fs::write(lists.join("broken.list"), [0xff, 0xfe]).unwrap();
        let private = NativeTransport {
            host: Host::new(
                crate::host::Runtime::Native,
                [(OsString::from("PATH"), root.as_os_str().to_owned())].into(),
            ),
            authorization: Authorization::Polkit,
        };
        let report = list_selected(&private, &root, &cancel, &["apt".into()], None);
        assert!(report.repositories.is_empty());
        assert_eq!(report.errors.len(), 1);
        assert_eq!(report.errors[0].backend, "apt");
        assert_eq!(report.errors[0].file, Some(lists.join("broken.list")));
        std::fs::remove_dir_all(root).unwrap();
    }
}
