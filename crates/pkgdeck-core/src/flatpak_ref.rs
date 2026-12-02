//! Bounded Flatpak reference parsing for explicit user-opened files and links.
use crate::{
    engine::EngineError,
    host::Host,
    package::{Package, PackageId, Scope, UpdateAvailability},
    process::{Cancellation, Limits},
};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

const MAX_BYTES: usize = 64 * 1024;
fn invalid(reason: impl ToString) -> EngineError {
    EngineError::InvalidResponse {
        backend: "flatpak".into(),
        reason: reason.to_string(),
    }
}
fn identifier(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn https_url(value: &str, suffix: &str) -> bool {
    let Some(rest) = value.strip_prefix("https://") else {
        return false;
    };
    let Some((authority, path)) = rest.split_once('/') else {
        return false;
    };
    !authority.is_empty()
        && !authority.contains('@')
        && !authority.contains('#')
        && !value.bytes().any(|b| b <= 0x20 || b == 0x7f)
        && path
            .split(['?', '#'])
            .next()
            .is_some_and(|path| path.ends_with(suffix))
}
fn reference_bytes(
    source: &str,
    cancel: &Cancellation,
    host: &Host,
) -> Result<Vec<u8>, EngineError> {
    if source.starts_with("https://") {
        if !https_url(source, ".flatpakref") {
            return Err(invalid("expected an HTTPS .flatpakref URL"));
        }
        let args = [
            "-q",
            "--silent",
            "--show-error",
            "--fail",
            "--proto",
            "=https",
            "--max-redirs",
            "0",
            "--max-filesize",
            "65536",
            "--connect-timeout",
            "5",
            "--max-time",
            "15",
            source,
        ]
        .map(OsString::from);
        let executable = host
            .resolve("curl")?
            .ok_or_else(|| invalid(crate::host::NO_CURL))?;
        let result = host.read(
            &executable,
            &args,
            Limits {
                timeout: Duration::from_secs(18),
                output_bytes: MAX_BYTES,
            },
            cancel,
        )?;
        if result.code != Some(0) || result.truncated {
            return Err(invalid("could not read bounded HTTPS Flatpak reference"));
        }
        Ok(result.stdout)
    } else {
        let path = Path::new(source);
        if !path.is_absolute() || path.extension().is_none_or(|ext| ext != "flatpakref") {
            return Err(invalid("expected an absolute .flatpakref path"));
        }
        let too_big = || invalid("expected a regular Flatpak reference no larger than 64 KiB");
        if !fs::symlink_metadata(path)
            .map_err(invalid)?
            .file_type()
            .is_file()
        {
            return Err(too_big());
        }
        let mut bytes = Vec::new();
        fs::File::open(path)
            .map_err(invalid)?
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(invalid)?;
        if bytes.len() > MAX_BYTES {
            return Err(too_big());
        }
        Ok(bytes)
    }
}
fn inspect_bytes(source: &str, bytes: &[u8]) -> Result<Package, EngineError> {
    parse(source, bytes).map(|(package, _)| package)
}
/// The package a reference installs, and the repository URL it names.
fn parse(source: &str, bytes: &[u8]) -> Result<(Package, String), EngineError> {
    let hash = hex::encode(Sha256::digest(bytes));
    let text = std::str::from_utf8(bytes).map_err(invalid)?;
    let mut section = "";
    let mut fields = std::collections::BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = &line[1..line.len() - 1];
            continue;
        }
        if section == "Flatpak Ref" {
            if let Some((key, value)) = line.split_once('=') {
                fields.insert(key.trim(), value.trim());
            }
        }
    }
    let name = *fields
        .get("Name")
        .ok_or_else(|| invalid("Flatpak reference lacks Name"))?;
    let branch = fields.get("Branch").copied().unwrap_or("master");
    let url = *fields
        .get("Url")
        .ok_or_else(|| invalid("Flatpak reference lacks repository URL"))?;
    if !identifier(name) || !identifier(branch) || !https_url(url, "") {
        return Err(invalid("invalid Flatpak name, branch, or repository URL"));
    }
    let runtime_repo = fields.get("RuntimeRepo").copied().unwrap_or("");
    if !runtime_repo.is_empty() && !https_url(runtime_repo, ".flatpakrepo") {
        return Err(invalid("invalid runtime repository URL"));
    }
    let title = fields.get("Title").copied().unwrap_or(name);
    let comment = fields.get("Comment").copied().unwrap_or_default();
    let runtime = match fields.get("IsRuntime").copied().unwrap_or("false") {
        "true" => true,
        "false" => false,
        _ => return Err(invalid("invalid IsRuntime value")),
    };
    let remote_name = fields
        .get("SuggestRemoteName")
        .copied()
        .unwrap_or("manager-selected");
    if remote_name != "manager-selected" && !identifier(remote_name) {
        return Err(invalid("invalid suggested Flatpak remote name"));
    }
    let signing_key = fields.get("GPGKey").is_some_and(|key| !key.is_empty());
    let arch = std::env::consts::ARCH;
    let scope = Scope::User {
        uid: rustix::process::getuid().as_raw(),
    };
    let summary = format!("{comment}{}Reference: {source}\n{}: {name}/{arch}/{branch}\nRepository to add if needed: {url}\nSuggested remote: {remote_name}\nSigning key: {}\nRuntime repository to add if needed: {}\nAdditional runtimes may be installed.", if comment.is_empty() { "" } else { "\n" }, if runtime { "Runtime" } else { "Application" }, if signing_key { "included" } else { "not included" }, if runtime_repo.is_empty() { "none" } else { runtime_repo });
    let package = Package {
        id: PackageId {
            backend: "flatpak".into(),
            name: name.into(),
            architecture: arch.into(),
            scope,
            remote: None,
            reference: Some(format!("flatpakref:{hash}:{source}")),
        },
        display_name: title.into(),
        summary,
        installed_version: None,
        // The branch isn't a version; a configured remote may know one.
        candidate_version: None,
        update: UpdateAvailability::Unknown,
        icon: None,
        component_ids: vec![name.into()],
        homepages: vec![],
        adopt_with: None,
        waiting_until: None,
    };
    Ok((package, url.into()))
}
pub fn inspect(source: &str, cancel: &Cancellation) -> Result<Package, EngineError> {
    let host = Host::current();
    let (mut package, url) = parse(source, &reference_bytes(source, cancel, &host)?)?;
    let home = host.var("HOME").map(PathBuf::from);
    package.candidate_version = remote_version(&installations(home.as_deref()), &url, &package.id);
    Ok(package)
}
/// The user's Flatpak installation, then the system's.
fn installations(home: Option<&Path>) -> Vec<PathBuf> {
    home.filter(|home| home.is_absolute())
        .map(|home| home.join(".local/share/flatpak"))
        .into_iter()
        .chain([PathBuf::from("/var/lib/flatpak")])
        .collect()
}
/// The newest release of `id`'s app in a remote already set up with the
/// reference's repository `url`, from that remote's AppStream data: what
/// installing the reference gets now.
fn remote_version(installations: &[PathBuf], url: &str, id: &PackageId) -> Option<String> {
    let url = url.trim_end_matches('/');
    installations.iter().find_map(|installation| {
        let config = read_text(&installation.join("repo/config"), MAX_BYTES * 16)?;
        let mut remote = "";
        config.lines().map(str::trim).find_map(|line| {
            if let Some(name) = line
                .strip_prefix("[remote \"")
                .and_then(|rest| rest.strip_suffix("\"]"))
            {
                remote = name;
                return None;
            }
            let value = line.strip_prefix("url=")?;
            if remote.is_empty() || !identifier(remote) || value.trim_end_matches('/') != url {
                return None;
            }
            let active = installation
                .join("appstream")
                .join(remote)
                .join(&id.architecture)
                .join("active");
            let xml = read_text(&active.join("appstream.xml"), CATALOG_BYTES).or_else(|| {
                let file = fs::File::open(active.join("appstream.xml.gz")).ok()?;
                let mut xml = String::new();
                flate2::read::GzDecoder::new(file)
                    .take(CATALOG_BYTES as u64)
                    .read_to_string(&mut xml)
                    .ok()?;
                Some(xml)
            })?;
            crate::flatpak_bundle::component_release(&xml, &id.name)
        })
    })
}
/// The most of a remote's AppStream data read to find one app's version.
const CATALOG_BYTES: usize = 64 * 1024 * 1024;
fn read_text(path: &Path, limit: usize) -> Option<String> {
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(limit as u64)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}
pub fn verified_source(
    id: &PackageId,
    cancel: &Cancellation,
) -> Result<Option<Vec<u8>>, EngineError> {
    let Some(reference) = id
        .reference
        .as_deref()
        .and_then(|value| value.strip_prefix("flatpakref:"))
    else {
        return Ok(None);
    };
    let (expected, source) = reference
        .split_once(':')
        .ok_or_else(|| invalid("invalid Flatpak reference identity"))?;
    let bytes = reference_bytes(source, cancel, &Host::current())?;
    let mut current = inspect_bytes(source, &bytes)?;
    if !matches!(&id.scope, Scope::System)
        && !matches!(&id.scope, Scope::User { uid } if *uid == rustix::process::getuid().as_raw())
    {
        return Err(invalid("invalid Flatpak installation scope"));
    }
    current.id.scope = id.scope.clone();
    if current.id != *id
        || current
            .id
            .reference
            .as_deref()
            .is_none_or(|value| !value.starts_with(&format!("flatpakref:{expected}:")))
    {
        return Err(invalid("Flatpak reference changed since preview"));
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_without_curl_says_so() {
        let empty =
            std::env::temp_dir().join(format!("pkgdeck-no-curl-ref-{}", std::process::id()));
        fs::create_dir_all(&empty).unwrap();
        let host = Host::new(
            crate::host::Runtime::Native,
            [(OsString::from("PATH"), empty.as_os_str().to_os_string())].into(),
        );
        let error = reference_bytes(
            "https://example.invalid/a.flatpakref",
            &Cancellation::default(),
            &host,
        )
        .unwrap_err();
        assert!(error.to_string().ends_with(crate::host::NO_CURL), "{error}");
        fs::remove_dir_all(empty).unwrap();
    }

    #[test]
    fn remote_reference_reads_bounded_https_without_following_redirects() {
        let base =
            std::env::temp_dir().join(format!("pkgdeck-flatpakref-https-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let script = base.join("curl");
        let calls = base.join("calls");
        let reference =
            b"[Flatpak Ref]\nName=org.example.Remote\nUrl=https://example.invalid/repo\n";
        fs::write(base.join("reference"), reference).unwrap();
        crate::test_support::write_executable(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n/bin/cat '{}'\n",
                calls.display(),
                base.join("reference").display()
            ),
        )
        .unwrap();
        let host = Host::new(
            crate::host::Runtime::Native,
            [(OsString::from("PATH"), base.as_os_str().to_os_string())]
                .into_iter()
                .collect(),
        );
        let cancel = Cancellation::default();
        let url = "https://example.invalid/a.flatpakref";
        let bytes = reference_bytes(url, &cancel, &host).unwrap();
        assert_eq!(bytes, reference);
        let package = inspect_bytes(url, &bytes).unwrap();
        assert_eq!(package.id.name, "org.example.Remote");
        // A branch isn't a version.
        assert_eq!(package.candidate_version, None);
        let args = fs::read_to_string(&calls).unwrap();
        assert!(args.contains("--max-redirs\n0\n"));
        assert!(args.contains("--proto\n=https\n"));
        assert!(args.ends_with("https://example.invalid/a.flatpakref\n"));
        assert!(reference_bytes("https://example.invalid/a.txt", &cancel, &host).is_err());
        assert!(reference_bytes("http://example.invalid/a.flatpakref", &cancel, &host).is_err());
        assert!(reference_bytes("https://example.invalid", &cancel, &host).is_err());
        crate::test_support::write_executable(&script, "#!/bin/sh\nexit 22\n").unwrap();
        assert!(reference_bytes(url, &cancel, &host).is_err());
        let cancelled = Cancellation::default();
        cancelled.cancel();
        assert!(matches!(
            reference_bytes(url, &cancelled, &host),
            Err(EngineError::Cancelled)
        ));
        fs::remove_file(&script).unwrap();
        assert!(reference_bytes(url, &cancel, &host).is_err());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn local_reference_rejects_symlinks_and_large_files_without_parsing() {
        let base =
            std::env::temp_dir().join(format!("pkgdeck-flatpakref-limits-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let source = base.join("reference.flatpakref");
        let mut reference =
            b"[Flatpak Ref]\nName=org.example.App\nUrl=https://example.invalid/repo\n".to_vec();
        reference.resize(65_536, b' ');
        fs::write(&source, &reference).expect("write a reference exactly at the limit");
        let wrong_extension = base.join("reference.txt");
        fs::write(&wrong_extension, &reference)
            .expect("keep the same bytes under a different suffix");
        let cancel = Cancellation::default();
        let valid = inspect(source.to_str().expect("fixture path is text"), &cancel)
            .expect("the complete reference fits");
        assert_eq!(valid.id.name, "org.example.App");
        assert!(inspect(
            wrong_extension.to_str().expect("fixture path is text"),
            &cancel
        )
        .is_err());
        let alias = base.join("alias.flatpakref");
        std::os::unix::fs::symlink(&source, &alias).unwrap();
        assert!(inspect(alias.to_str().unwrap(), &cancel).is_err());
        let oversized = fs::OpenOptions::new().write(true).open(&source).unwrap();
        oversized
            .set_len(65_537)
            .expect("extend one byte past the supported size");
        assert!(inspect(source.to_str().unwrap(), &cancel).is_err());
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn parses_valid_reference_and_rejects_bad_origins() {
        let base = std::env::temp_dir().join(format!("pkgdeck-flatpakref-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let path = base.join("Example App.flatpakref");
        fs::write(&path, "[Flatpak Ref]\nName=org.example.App\nTitle=App [Preview]\nBranch=stable\nUrl=https://example.org/repo\nRuntimeRepo=https://example.org/runtime.flatpakrepo\n").unwrap();
        let cancel = Cancellation::default();
        let package = inspect(path.to_str().unwrap(), &cancel).unwrap();
        assert_eq!(package.id.name, "org.example.App");
        assert_eq!(package.display_name, "App [Preview]");
        assert!(verified_source(&package.id, &cancel).unwrap().is_some());
        let different_application = PackageId {
            name: "org.example.Another".into(),
            ..package.id.clone()
        };
        assert!(verified_source(&different_application, &cancel).is_err());
        let mut system = package.id.clone();
        system.scope = Scope::System;
        assert!(verified_source(&system, &cancel).unwrap().is_some());
        let mut other_user = package.id.clone();
        other_user.scope = Scope::User {
            uid: rustix::process::getuid().as_raw().saturating_add(1),
        };
        assert!(verified_source(&other_user, &cancel).is_err());
        // A reference without its hash names nothing to compare.
        let unhashed = PackageId {
            reference: Some(format!("flatpakref:{}", path.display())),
            ..package.id.clone()
        };
        assert_eq!(
            verified_source(&unhashed, &cancel),
            Err(invalid("invalid Flatpak reference identity"))
        );
        fs::write(
            &path,
            "[Flatpak Ref]\nName=org.example.Other\nUrl=https://example.org/repo\n",
        )
        .unwrap();
        assert!(verified_source(&package.id, &cancel).is_err());
        assert!(!https_url(
            "https://user@example.org/app.flatpakref",
            ".flatpakref"
        ));
        // Whitespace and every control character, DEL included, would reach
        // curl inside its one URL argument; artifact::https_source refuses them too.
        for byte in (0u8..=0x20).chain([0x7f]) {
            let url = format!("https://example.org/a{}b.flatpakref", byte as char);
            assert!(!https_url(&url, ".flatpakref"), "byte {byte:#04x}");
            assert!(!crate::artifact::https_source(&url), "byte {byte:#04x}");
        }
        assert!(https_url(
            "https://example.org/a~b.flatpakref",
            ".flatpakref"
        ));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn reference_metadata_rejects_invalid_identity_scope_and_repository() {
        let source = "/tmp/example.flatpakref";
        for body in [
            "[Flatpak Ref]\nUrl=https://example.invalid/repo\n",
            "[Flatpak Ref]\nName=org.example.App\n",
            "[Flatpak Ref]\nName=-bad\nUrl=https://example.invalid/repo\n",
            "[Flatpak Ref]\nName=org.example.App\nBranch=-bad\nUrl=https://example.invalid/repo\n",
            "[Flatpak Ref]\nName=org.example.App\nUrl=http://example.invalid/repo\n",
            "[Flatpak Ref]\nName=org.example.App\nUrl=https://example.invalid/repo\nRuntimeRepo=http://example.invalid/runtime.flatpakrepo\n",
            "[Flatpak Ref]\nName=org.example.App\nUrl=https://example.invalid/repo\nIsRuntime=perhaps\n",
            "[Flatpak Ref]\nName=org.example.App\nUrl=https://example.invalid/repo\nSuggestRemoteName=-bad\n",
        ] {
            assert!(inspect_bytes(source, body.as_bytes()).is_err(), "{body}");
        }
        assert!(inspect_bytes(source, &[0xff]).is_err());
        let commented = inspect_bytes(
            source,
            b"[Other]\nName=ignored\n[Flatpak Ref]\n# a comment\nName=org.example.App\nUrl=https://example.invalid/repo\n",
        )
        .unwrap();
        assert_eq!(commented.id.name, "org.example.App");
        let runtime = inspect_bytes(source, b"[Flatpak Ref]\nName=org.example.Runtime\nUrl=https://example.invalid/repo\nIsRuntime=true\nGPGKey=synthetic\nSuggestRemoteName=example\n").unwrap();
        assert!(runtime.summary.contains("Runtime:"));
        assert!(runtime.summary.contains("Signing key: included"));
        assert!(runtime.summary.contains("Suggested remote: example"));
        assert!(runtime.summary.starts_with("Reference: "));
        let described = inspect_bytes(
            source,
            b"[Flatpak Ref]\nName=org.example.App\nUrl=https://example.invalid/repo\nComment=Does example things\n",
        )
        .unwrap();
        assert_eq!(
            described.summary.lines().take(2).collect::<Vec<_>>(),
            ["Does example things", "Reference: /tmp/example.flatpakref"]
        );
    }

    #[test]
    fn a_configured_remote_names_the_version_a_reference_installs() {
        let base =
            std::env::temp_dir().join(format!("pkgdeck-flatpakref-remote-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (user, system) = (base.join("user"), base.join("system"));
        let app = |name: &str| PackageId {
            backend: "flatpak".into(),
            name: name.into(),
            architecture: "x86_64".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        };
        let catalog = |installation: &Path, remote: &str, version: &str, gzipped: bool| {
            let active = installation
                .join("appstream")
                .join(remote)
                .join("x86_64/active");
            fs::create_dir_all(&active).unwrap();
            let xml = format!("<components><component><id>org.example.App</id><releases><release version=\"{version}\"/></releases></component></components>");
            if gzipped {
                let mut gzip = flate2::write::GzEncoder::new(
                    fs::File::create(active.join("appstream.xml.gz")).unwrap(),
                    flate2::Compression::default(),
                );
                std::io::Write::write_all(&mut gzip, xml.as_bytes()).unwrap();
                gzip.finish().unwrap();
            } else {
                fs::write(active.join("appstream.xml"), xml).unwrap();
            }
        };
        for installation in [&user, &system] {
            fs::create_dir_all(installation.join("repo")).unwrap();
        }
        // The user's remote is another repository; the system's matches,
        // with or without the trailing slash, and its catalog is gzipped.
        fs::write(
            user.join("repo/config"),
            "[core]\nurl=https://example.invalid/repo\n[remote \"other\"]\nurl=https://other.invalid/repo\n[remote \"not a remote\"]\nurl=https://example.invalid/repo/\n",
        )
        .unwrap();
        catalog(&user, "other", "9", false);
        catalog(&user, "not a remote", "99", false);
        fs::write(
            system.join("repo/config"),
            format!(
                "#{}\n[remote \"example\"]\ngpg-verify=true\nurl=https://example.invalid/repo/\n",
                ".".repeat(80_000)
            ),
        )
        .unwrap();
        catalog(&system, "example", "1.2.2", true);
        let both = [user.clone(), system.clone()];
        let url = "https://example.invalid/repo";
        assert_eq!(
            remote_version(&both, url, &app("org.example.App")).as_deref(),
            Some("1.2.2")
        );
        assert_eq!(remote_version(&both, url, &app("org.example.Other")), None);
        assert_eq!(
            remote_version(
                &both,
                "https://unknown.invalid/repo",
                &app("org.example.App")
            ),
            None
        );
        // A plain catalog is read first; a remote with none says nothing.
        catalog(&system, "example", "1.3", false);
        let plain_catalog = system.join("appstream/example/x86_64/active/appstream.xml");
        let contents = fs::read_to_string(&plain_catalog).expect("read the synthetic catalog");
        fs::write(
            &plain_catalog,
            format!("{}{contents}", " ".repeat(2_097_152)),
        )
        .expect("put the app after the catalog header and spacing");
        assert_eq!(
            remote_version(&both, url, &app("org.example.App")).as_deref(),
            Some("1.3")
        );
        fs::remove_dir_all(system.join("appstream")).unwrap();
        assert_eq!(remote_version(&both, url, &app("org.example.App")), None);
        assert_eq!(
            remote_version(&[base.join("none")], url, &app("org.example.App")),
            None
        );
        assert_eq!(
            installations(Some(Path::new("/home/user"))),
            [
                PathBuf::from("/home/user/.local/share/flatpak"),
                PathBuf::from("/var/lib/flatpak")
            ]
        );
        assert_eq!(
            installations(Some(Path::new("relative"))),
            [PathBuf::from("/var/lib/flatpak")]
        );
        assert_eq!(installations(None), [PathBuf::from("/var/lib/flatpak")]);
        // Text that is not UTF-8 is not read.
        fs::write(base.join("binary"), [0xff, 0xfe]).unwrap();
        assert_eq!(read_text(&base.join("binary"), 16), None);
        fs::remove_dir_all(base).unwrap();
    }
}
