use super::appimage_contents::{self, Contents, Icon};
use super::appimage_electron::{self, Feed};
use super::appimage_github;
use super::desktop_exec;
use crate::{
    engine::*,
    host::Host,
    package::*,
    process::{self, Cancellation, ExecutionError, Limits},
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};

const MAX_IMPORT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Shown when an AppImage names no version.
const UNKNOWN_VERSION: &str = "local";
/// What's remembered of each AppImage. The name changes when there's more to
/// read from inside them, so files already seen are read again.
const CONTENTS_FILE: &str = "appimage-contents-2.json";
const OLD_CONTENTS_FILE: &str = "appimage-contents.json";

const CAPABILITIES: &[Capability] = &[
    Capability::Search,
    Capability::Details,
    Capability::Installed,
    Capability::Install,
    Capability::Remove,
    Capability::Upgrade,
    Capability::Clean,
];

/// How an AppImage starts from its menu entry. PkgDeck can change it only
/// for AppImages it manages (`editable`), whose entry it wrote.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct LaunchSettings {
    /// The arguments after the program, as written (`--no-sandbox %U`).
    pub arguments: String,
    pub environment: Vec<(String, String)>,
    pub editable: bool,
}

/// Where an AppImage PkgDeck manages gets its updates: a GitHub project's
/// releases when one is set, else its own update address (`builtin`).
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct UpdateSource {
    pub github: Option<String>,
    pub builtin: bool,
    pub editable: bool,
}

/// The file an installed AppImage starts from, as its page shows it.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct AppFile {
    pub path: PathBuf,
    pub bytes: u64,
    /// When the file last changed (installed or updated), in seconds since 1970.
    pub modified: i64,
    pub managed: bool,
    /// Its runtime needs FUSE 2 (`libfuse.so.2`) and this computer lacks
    /// it, so PkgDeck starts it unpacked instead.
    pub without_fuse: bool,
}
/// Where `libfuse.so.2` is found on common Linux systems.
const FUSE2_LIBRARIES: [&str; 6] = [
    "/usr/lib/x86_64-linux-gnu/libfuse.so.2",
    "/usr/lib/aarch64-linux-gnu/libfuse.so.2",
    "/lib/x86_64-linux-gnu/libfuse.so.2",
    "/usr/lib64/libfuse.so.2",
    "/usr/lib/libfuse.so.2",
    "/lib64/libfuse.so.2",
];

/// How long a GitHub answer is used before asking again. GitHub allows 60
/// questions an hour without signing in, shared by everything on the network.
const GITHUB_REUSE_SECONDS: u64 = 15 * 60;

/// Imports only Type 2 AppImages into PkgDeck-owned storage. Metadata inspection
/// reads the ELF header; imported files are never executed by this backend.
/// Size and modification time: an AppImage is unchanged while they are.
type ContentsKey = (u64, i64, i64);

struct DownloadAsset<'a> {
    url: &'a str,
    name: &'a str,
    size: u64,
    architecture: &'a str,
}

pub struct AppImage {
    root: PathBuf,
    applications: PathBuf,
    uid: u32,
    /// Homebrew Caskrooms whose `app_image` casks own AppImages outside PkgDeck.
    caskrooms: Vec<PathBuf>,
    #[cfg(test)]
    updater: Option<PathBuf>,
    #[cfg(test)]
    curl: Option<PathBuf>,
    /// Whether FUSE 2 is installed, decided by a test.
    #[cfg(test)]
    fuse2: Option<bool>,
}

impl AppImage {
    pub fn native() -> Self {
        Self::for_host(&Host::current())
    }
    /// The AppImages of `host`'s data folder and Homebrew Caskrooms.
    fn for_host(host: &Host) -> Self {
        let data = host
            .var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                host.var("HOME")
                    .map(|home| PathBuf::from(home).join(".local/share"))
            })
            .unwrap_or_else(|| PathBuf::from("/nonexistent/pkgdeck-host-data-unavailable"));
        let caskrooms = host
            .var("HOMEBREW_PREFIX")
            .map(PathBuf::from)
            .into_iter()
            .chain(
                host.var("HOME")
                    .map(|home| PathBuf::from(home).join(".linuxbrew")),
            )
            .chain([PathBuf::from("/home/linuxbrew/.linuxbrew")])
            .filter(|prefix| prefix.is_absolute())
            .map(|prefix| prefix.join("Caskroom"))
            .collect();
        Self {
            caskrooms,
            ..Self::with_data(&data)
        }
    }
    /// The AppImages of a data folder (`XDG_DATA_HOME`): PkgDeck's own and
    /// those its desktop entries start. Homebrew's are not told apart.
    pub fn with_data(data: &Path) -> Self {
        Self {
            root: data.join("pkgdeck/appimages"),
            applications: data.join("applications"),
            uid: rustix::process::getuid().as_raw(),
            caskrooms: vec![],
            #[cfg(test)]
            updater: None,
            #[cfg(test)]
            curl: None,
            #[cfg(test)]
            fuse2: None,
        }
    }
    #[cfg(test)]
    pub fn new(root: PathBuf, applications: PathBuf, uid: u32) -> Self {
        Self {
            root,
            applications,
            uid,
            caskrooms: vec![],
            updater: None,
            curl: None,
            fuse2: None,
        }
    }
    #[cfg(test)]
    fn with_caskroom(mut self, caskroom: PathBuf) -> Self {
        self.caskrooms.push(caskroom);
        self
    }
    #[cfg(test)]
    #[cfg(target_os = "linux")]
    fn with_updater(mut self, updater: PathBuf) -> Self {
        self.updater = Some(updater);
        self
    }
    fn scope(&self) -> Scope {
        Scope::User { uid: self.uid }
    }
    /// The installed AppImage a file with this `digest` becomes once
    /// PkgDeck installs it.
    pub fn installed_id(&self, digest: &str, architecture: &str) -> PackageId {
        PackageId {
            backend: "appimage".into(),
            name: format!("pkgdeck-{digest}.AppImage"),
            architecture: architecture.into(),
            scope: self.scope(),
            remote: None,
            reference: None,
        }
    }
    pub fn import_scope(&self) -> Scope {
        Scope::Environment {
            path: self.root.clone(),
        }
    }
    /// Start an AppImage file where it is, without installing it, as a
    /// file manager does.
    pub fn run_file(&self, path: &Path) -> Result<(), EngineError> {
        let command = self.run_command(path, rustix::process::getuid().as_raw())?;
        Self::spawn(&command)
    }
    /// Start `command` on its own, on the host when PkgDeck is a Flatpak.
    fn spawn(command: &desktop_exec::Command) -> Result<(), EngineError> {
        desktop_exec::spawn(command, Self::bridge(Host::current().runtime))
            .map_err(|e| Self::invalid(format!("couldn't start it: {e}")))
    }
    /// What starts a program outside the sandbox `runtime` is.
    fn bridge(runtime: crate::host::Runtime) -> Option<&'static Path> {
        (runtime == crate::host::Runtime::Flatpak).then(|| Path::new("flatpak-spawn"))
    }
    /// How `path` starts. A file `uid` owns that can't run yet is allowed
    /// to, as a file manager's "allow executing" does.
    fn run_command(&self, path: &Path, uid: u32) -> Result<desktop_exec::Command, EngineError> {
        if !path.is_absolute() {
            return Err(Self::invalid("expected an absolute path"));
        }
        Self::type2(path)?;
        let metadata = fs::metadata(path).map_err(|e| Self::invalid(e.to_string()))?;
        let mode = metadata.permissions().mode();
        if mode & 0o100 == 0 {
            if metadata.uid() != uid {
                return Err(Self::invalid("it isn't allowed to run, and it isn't yours"));
            }
            let allowed = fs::Permissions::from_mode(mode | 0o100);
            fs::set_permissions(path, allowed).map_err(|e| Self::invalid(e.to_string()))?;
        }
        let mut command = desktop_exec::Command {
            environment: Vec::new(),
            program: path.to_string_lossy().into_owned(),
            arguments: Vec::new(),
        };
        if Self::needs_fuse2(path) && !self.has_fuse2() {
            command
                .environment
                .push(("APPIMAGE_EXTRACT_AND_RUN".into(), "1".into()));
        }
        Ok(command)
    }
    fn invalid(reason: impl Into<String>) -> EngineError {
        EngineError::InvalidResponse {
            backend: "appimage".into(),
            reason: reason.into(),
        }
    }
    fn type2(path: &Path) -> Result<String, EngineError> {
        let metadata = fs::symlink_metadata(path).map_err(|e| Self::invalid(e.to_string()))?;
        if !metadata.file_type().is_file() || metadata.len() > MAX_IMPORT_BYTES {
            return Err(Self::invalid(
                "expected a regular AppImage no larger than 2 GiB",
            ));
        }
        let mut file = fs::File::open(path).map_err(|e| Self::invalid(e.to_string()))?;
        let mut header = [0; 64];
        file.read_exact(&mut header)
            .map_err(|e| Self::invalid(e.to_string()))?;
        if &header[..4] != b"\x7fELF" || &header[8..11] != b"AI\x02" {
            return Err(Self::invalid("expected a Type 2 AppImage ELF file"));
        }
        if header[4] != 2
            || header[5] != 1
            || header[6] != 1
            || u32::from_le_bytes(header[20..24].try_into().unwrap()) != 1
            || u16::from_le_bytes(header[52..54].try_into().unwrap()) != 64
        {
            return Err(Self::invalid("malformed or unsupported ELF header"));
        }
        let arch = match u16::from_le_bytes([header[18], header[19]]) {
            62 => "x86_64",
            183 => "aarch64",
            _ => return Err(Self::invalid("unsupported AppImage architecture")),
        };
        Ok(arch.into())
    }
    fn digest(path: &Path, cancel: &Cancellation) -> Result<String, EngineError> {
        Self::digest_bounded(path, MAX_IMPORT_BYTES, cancel)
    }
    /// Hashing a large file takes a while, so cancellation is checked per chunk.
    fn digest_bounded(
        path: &Path,
        limit: u64,
        cancel: &Cancellation,
    ) -> Result<String, EngineError> {
        Ok(hex::encode(Self::hash_bounded::<Sha256>(
            path, limit, cancel,
        )?))
    }
    fn hash_bounded<D: Digest>(
        path: &Path,
        limit: u64,
        cancel: &Cancellation,
    ) -> Result<Vec<u8>, EngineError> {
        let mut file = fs::File::open(path).map_err(|e| Self::invalid(e.to_string()))?;
        let mut hash = D::new();
        let mut buffer = [0_u8; crate::READ_CHUNK];
        let mut total = 0_u64;
        loop {
            if cancel.requested() {
                return Err(EngineError::Cancelled);
            }
            let count = file
                .read(&mut buffer)
                .map_err(|e| Self::invalid(e.to_string()))?;
            if count == 0 {
                break;
            }
            total += count as u64;
            if total > limit {
                return Err(Self::invalid("AppImage exceeds 2 GiB"));
            }
            hash.update(&buffer[..count]);
        }
        Ok(hash.finalize().to_vec())
    }
    /// Hashes `path` and requires the digest the user reviewed.
    fn verify_digest(
        path: &Path,
        expected: &str,
        cancel: &Cancellation,
    ) -> Result<(), EngineError> {
        if Self::digest(path, cancel)? != expected {
            return Err(Self::invalid("AppImage changed or was not previewed"));
        }
        Ok(())
    }
    fn copy_bounded(
        input: &mut impl Read,
        output: &mut impl Write,
        cancel: &Cancellation,
    ) -> Result<(), EngineError> {
        let mut copied = 0_u64;
        let mut buffer = [0_u8; crate::READ_CHUNK];
        loop {
            if cancel.requested() {
                return Err(EngineError::Cancelled);
            }
            let count = input
                .read(&mut buffer)
                .map_err(|e| Self::invalid(e.to_string()))?;
            if count == 0 {
                break;
            }
            copied += count as u64;
            if copied > MAX_IMPORT_BYTES {
                return Err(Self::invalid("AppImage exceeds 2 GiB"));
            }
            output
                .write_all(&buffer[..count])
                .map_err(|e| Self::invalid(e.to_string()))?;
        }
        Ok(())
    }
    /// [`Self::copy_bounded`] to a file, then to the disk.
    fn copy_durably(
        input: &mut impl Read,
        output: &mut fs::File,
        cancel: &Cancellation,
    ) -> Result<(), EngineError> {
        Self::copy_bounded(input, output, cancel)?;
        output.sync_all().map_err(|e| Self::invalid(e.to_string()))
    }
    /// Makes `temporary` executable and puts it at `target` with `put`.
    fn place(
        temporary: &Path,
        target: &Path,
        put: fn(&Path, &Path) -> std::io::Result<()>,
    ) -> Result<(), EngineError> {
        fs::set_permissions(temporary, fs::Permissions::from_mode(0o755))
            .and_then(|()| put(temporary, target))
            .map_err(|e| Self::invalid(e.to_string()))
    }
    fn has_update_metadata(path: &Path) -> Result<bool, EngineError> {
        let len = fs::metadata(path)
            .map_err(|e| Self::invalid(e.to_string()))?
            .len();
        let file = fs::File::open(path).map_err(|e| Self::invalid(e.to_string()))?;
        let header = Self::read_at(&file, 0, 64)?;
        let offset = u64::from_le_bytes(header[40..48].try_into().unwrap());
        let entry_size = u16::from_le_bytes(header[58..60].try_into().unwrap()) as u64;
        let count = u16::from_le_bytes(header[60..62].try_into().unwrap()) as u64;
        let names_index = u16::from_le_bytes(header[62..64].try_into().unwrap()) as u64;
        if offset == 0 && count == 0 {
            return Ok(false);
        }
        if entry_size != 64
            || count == 0
            || count > 4096
            || names_index >= count
            || offset
                .checked_add(entry_size * count)
                .is_none_or(|end| end > len)
        {
            return Err(Self::invalid("invalid ELF section table"));
        }
        let entries = Self::read_at(&file, offset, entry_size * count)?;
        let names = &entries[(names_index * 64) as usize..((names_index + 1) * 64) as usize];
        let names_offset = u64::from_le_bytes(names[24..32].try_into().unwrap());
        let names_size = u64::from_le_bytes(names[32..40].try_into().unwrap());
        if names_size > 1024 * 1024
            || names_offset
                .checked_add(names_size)
                .is_none_or(|end| end > len)
        {
            return Err(Self::invalid("invalid ELF section names"));
        }
        let strings = Self::read_at(&file, names_offset, names_size)?;
        for entry in entries.as_chunks::<64>().0 {
            let index = u32::from_le_bytes(entry[..4].try_into().unwrap()) as usize;
            if strings
                .get(index..)
                .is_some_and(|suffix| suffix.starts_with(b".upd_info\0"))
            {
                let data_offset = u64::from_le_bytes(entry[24..32].try_into().unwrap());
                let data_size = u64::from_le_bytes(entry[32..40].try_into().unwrap());
                if data_size == 0
                    || data_size > 4096
                    || data_offset
                        .checked_add(data_size)
                        .is_none_or(|end| end > len)
                {
                    return Err(Self::invalid("invalid AppImage update metadata"));
                }
                let data = Self::read_at(&file, data_offset, data_size)?;
                return Ok(data.iter().any(|byte| !matches!(byte, 0 | b' ' | b'\n')));
            }
        }
        Ok(false)
    }
    /// The `len` bytes of `file` at `offset`.
    fn read_at(file: &fs::File, offset: u64, len: u64) -> Result<Vec<u8>, EngineError> {
        use std::os::unix::fs::FileExt;
        let mut bytes = vec![0_u8; len as usize];
        file.read_exact_at(&mut bytes, offset)
            .map_err(|e| Self::invalid(e.to_string()))?;
        Ok(bytes)
    }
    /// The `Exec=` value's program part: the managed file, quoted.
    fn exec_program(destination: &Path) -> String {
        let escaped = destination
            .display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%");
        format!("\"{escaped}\"")
    }
    /// A desktop entry for a managed AppImage, from what the AppImage says
    /// about itself: its name, description, icon, categories and the
    /// arguments its own entry starts it with.
    fn desktop_entry(
        destination: &Path,
        fallback_name: &str,
        contents: &Contents,
        icon: Option<&Path>,
    ) -> String {
        let line = |value: &str| value.replace(['\n', '\r'], " ");
        let mut entry = format!(
            "[Desktop Entry]\nType=Application\nName={}\n",
            line(contents.name.as_deref().unwrap_or(fallback_name))
        );
        if let Some(comment) = &contents.comment {
            entry += &format!("Comment={}\n", line(comment));
        }
        if let Some(icon) = icon {
            entry += &format!("Icon={}\n", line(&icon.display().to_string()));
        }
        let arguments = contents.arguments.as_deref().map_or_else(
            || "%U".to_string(),
            |arguments| line(arguments).replace('\\', "\\\\"),
        );
        entry += &format!(
            "Exec={} {arguments}\nTryExec={}\nTerminal=false\nCategories={}\n",
            Self::exec_program(destination),
            line(&destination.display().to_string()),
            line(contents.categories.as_deref().unwrap_or("Utility;"))
        );
        if let Some(class) = &contents.startup_wm_class {
            entry += &format!("StartupWMClass={}\n", line(class));
        }
        if let Some(version) = &contents.version {
            entry += &format!("X-AppImage-Version={}\n", line(version));
        }
        entry
    }
    /// What the AppImage at `path` says about itself, remembered while the
    /// file is unchanged, here and on disk so the next start doesn't open
    /// the image again. Unreadable contents count as empty. Only contents
    /// just read carry the icon; save it with [`Self::icon_for`].
    fn contents(&self, path: &Path) -> Arc<Contents> {
        type Seen = HashMap<PathBuf, (ContentsKey, Arc<Contents>)>;
        static SEEN: OnceLock<Mutex<Seen>> = OnceLock::new();
        let key = fs::metadata(path)
            .ok()
            .map(|m| (m.len(), m.mtime(), m.mtime_nsec()));
        let seen = SEEN.get_or_init(Default::default);
        if let Some((_, contents)) = seen
            .lock()
            .unwrap()
            .get(path)
            .filter(|(known, _)| Some(*known) == key)
        {
            return contents.clone();
        }
        let remembered = key.and_then(|key| {
            self.remembered_contents()
                .remove(&path.display().to_string())
                .filter(|(known, _)| *known == key)
                .map(|(_, contents)| Arc::new(contents))
        });
        if let (Some(contents), Some(key)) = (remembered, key) {
            seen.lock()
                .unwrap()
                .insert(path.to_path_buf(), (key, contents.clone()));
            return contents;
        }
        let contents = appimage_contents::read(path).unwrap_or_default();
        if let Some(key) = key {
            let kept = Contents {
                icon: None,
                ..contents.clone()
            };
            self.remember_contents(path, key, &kept);
            seen.lock()
                .unwrap()
                .insert(path.to_path_buf(), (key, Arc::new(kept)));
        }
        Arc::new(contents)
    }
    /// What the AppImages opened in this run say about themselves, by digest:
    /// one opened from a link is gone by the time its install is reviewed.
    fn opened() -> &'static Mutex<HashMap<String, Arc<Contents>>> {
        static OPENED: OnceLock<Mutex<HashMap<String, Arc<Contents>>>> = OnceLock::new();
        OPENED.get_or_init(Default::default)
    }
    /// Where what AppImages say about themselves is remembered, next to the
    /// icons read out of them.
    fn contents_file(&self) -> PathBuf {
        self.root.with_file_name(CONTENTS_FILE)
    }
    fn remembered_contents(&self) -> HashMap<String, (ContentsKey, Contents)> {
        fs::read(self.contents_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }
    /// Remember `contents` for `path`, dropping AppImages that are gone.
    fn remember_contents(&self, path: &Path, key: ContentsKey, contents: &Contents) {
        let _ = fs::remove_file(self.root.with_file_name(OLD_CONTENTS_FILE));
        let mut all = self.remembered_contents();
        all.retain(|known, _| Path::new(known).is_file());
        all.insert(path.display().to_string(), (key, contents.clone()));
        let file = self.contents_file();
        let Some(dir) = file.parent() else { return };
        let temporary = dir.join(format!(".appimage-contents.{}", std::process::id()));
        let written = fs::create_dir_all(dir)
            .and_then(|()| fs::write(&temporary, serde_json::to_vec(&all).unwrap_or_default()))
            .and_then(|()| fs::rename(&temporary, &file));
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
    }
    /// The icon saved as `key` for the AppImage at `path`: the one already
    /// saved, else the one in `contents`, else read out of the image.
    fn icon_for(&self, key: &str, path: &Path, contents: &Contents) -> Option<PathBuf> {
        if let Some(saved) = ["png", "svg"]
            .into_iter()
            .map(|extension| self.icons().join(format!("{key}.{extension}")))
            .find(|icon| icon.is_file())
        {
            return Some(saved);
        }
        match &contents.icon {
            Some(icon) => self.save_icon(key, icon),
            None => appimage_contents::read(path)
                .ok()?
                .icon
                .and_then(|icon| self.save_icon(key, &icon)),
        }
    }
    /// Icons PkgDeck read out of AppImages live next to its AppImage folder,
    /// which holds nothing but managed AppImages.
    fn icons(&self) -> PathBuf {
        self.root.with_file_name("appimage-icons")
    }
    /// Save `icon` as `<key>.<png|svg>` among the icons, replacing an older
    /// one with the same key.
    fn save_icon(&self, key: &str, icon: &Icon) -> Option<PathBuf> {
        let dir = self.icons();
        let path = dir.join(format!("{key}.{}", icon.extension));
        if fs::read(&path).is_ok_and(|bytes| bytes == icon.bytes) {
            return Some(path);
        }
        fs::create_dir_all(&dir).ok()?;
        let temporary = dir.join(format!(".{key}.{}", std::process::id()));
        let written =
            fs::write(&temporary, &icon.bytes).and_then(|()| fs::rename(&temporary, &path));
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
            return None;
        }
        Some(path)
    }
    fn remove_icons(&self, key: &str) {
        for extension in ["png", "svg"] {
            let _ = fs::remove_file(self.icons().join(format!("{key}.{extension}")));
        }
    }
    /// `~/…` for paths in the home folder, as people know them.
    fn shown_path(path: &Path) -> String {
        Self::shown_under(path, Host::current().var("HOME"))
    }
    /// `path`, with `~` for `home`.
    fn shown_under(path: &Path, home: Option<std::ffi::OsString>) -> String {
        home.and_then(|home| {
            path.strip_prefix(home)
                .ok()
                .map(|rest| format!("~/{}", rest.display()))
        })
        .unwrap_or_else(|| path.display().to_string())
    }
    fn existing_import(
        destination: &Path,
        entry: &Path,
        digest: &str,
    ) -> Result<bool, EngineError> {
        if destination.symlink_metadata().is_err() && entry.symlink_metadata().is_err() {
            return Ok(false);
        }
        let identical = destination
            .symlink_metadata()
            .is_ok_and(|meta| meta.file_type().is_file())
            && entry
                .symlink_metadata()
                .is_ok_and(|meta| meta.file_type().is_file())
            && Self::digest(destination, &Cancellation::default())
                .ok()
                .as_deref()
                == Some(digest)
            && Self::exec_line(entry)
                .and_then(|exec| desktop_exec::Command::parse(&exec))
                .is_some_and(|command| Path::new(&command.program) == destination);
        if identical {
            Ok(true)
        } else {
            Err(Self::invalid(
                "AppImage destination conflicts with an existing installation",
            ))
        }
    }
    fn managed_name(name: &str) -> bool {
        name.len() == 81
            && name.starts_with("pkgdeck-")
            && name.ends_with(".AppImage")
            && name[8..72].bytes().all(|b| b.is_ascii_hexdigit())
    }
    /// Whether two AppImages are the same app: the same name, and the same
    /// window class when both say one.
    fn same_app(a: &Contents, b: &Contents) -> bool {
        let plain = |name: &str| name.to_lowercase().replace([' ', '-', '_', '.'], "");
        a.name
            .as_deref()
            .zip(b.name.as_deref())
            .is_some_and(|(a, b)| !plain(a).is_empty() && plain(a) == plain(b))
            && match (&a.startup_wm_class, &b.startup_wm_class) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            }
    }
    /// The AppImages PkgDeck manages of the app in `contents` for
    /// `architecture`, other than `except`: the latest installed first.
    fn managed_copies(
        &self,
        contents: &Contents,
        architecture: &str,
        except: &Path,
    ) -> Vec<(std::time::SystemTime, PathBuf)> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return vec![];
        };
        let mut copies: Vec<_> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path != except
                    && path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(Self::managed_name)
                    && Self::type2(path).is_ok_and(|found| found == architecture)
                    && Self::same_app(contents, &self.contents(path))
            })
            .filter_map(|path| Some((fs::metadata(&path).ok()?.modified().ok()?, path)))
            .collect();
        copies.sort_by(|a, b| b.cmp(a));
        copies
    }
    /// Remove an AppImage PkgDeck manages, with its menu entry, icons and
    /// update source.
    fn remove_managed(&self, name: &str) -> Result<(), EngineError> {
        fs::remove_file(self.root.join(name)).map_err(|e| Self::invalid(e.to_string()))?;
        let _ = fs::remove_file(
            self.applications
                .join(format!("pkgdeck-{}.desktop", &name[8..72])),
        );
        self.remove_icons(&name[..72]);
        let _ = self.save_github_source(name, None);
        Ok(())
    }
    /// A new copy of an app PkgDeck already manages replaced `old`: where it
    /// updated from carries over, then the old copy goes.
    fn replace_managed(&self, old: &Path, new: &str) -> Result<(), EngineError> {
        let old_name = old
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        self.github_source(old_name).map_or(Ok(()), |repository| {
            self.save_github_source(new, Some(&repository))
        })?;
        self.remove_managed(old_name)
    }
    fn package(&self, path: PathBuf) -> Result<Package, EngineError> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| Self::invalid("managed filename is not UTF-8"))?;
        if !Self::managed_name(name) {
            return Err(Self::invalid("unmanaged AppImage filename"));
        }
        let architecture = Self::type2(&path)?;
        let digest = &name[8..72];
        let contents = self.contents(&path);
        let version = contents
            .version
            .clone()
            .unwrap_or_else(|| UNKNOWN_VERSION.into());
        let icon = self.icon_for(&format!("pkgdeck-{digest}"), &path, &contents);
        Ok(Package {
            id: PackageId {
                backend: "appimage".into(),
                name: name.into(),
                architecture,
                scope: self.scope(),
                remote: None,
                reference: None,
            },
            display_name: contents
                .name
                .clone()
                .unwrap_or_else(|| "Imported AppImage".into()),
            summary: contents.comment.clone().unwrap_or_default(),
            installed_version: Some(version.clone()),
            candidate_version: Some(version),
            update: if Self::has_update_metadata(&path)?
                || self.github_source(name).is_some()
                || contents.update_feed.is_some()
            {
                UpdateAvailability::Unknown
            } else {
                UpdateAvailability::Current
            },
            icon,
            component_ids: vec![],
            homepages: vec![],
            adopt_with: None,
            waiting_until: None,
        })
    }
    fn installed_packages(&self) -> Result<Vec<Package>, EngineError> {
        let mut packages = match fs::read_dir(&self.root) {
            Ok(entries) => entries
                .filter_map(Result::ok)
                .map(|e| self.package(e.path()))
                .collect::<Result<Vec<_>, _>>()?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(Self::invalid(e.to_string())),
        };
        packages.extend(self.external_packages()?);
        // One external AppImage is commonly referenced by several desktop
        // entries (application launcher, Gear Lever entry, stale copies).
        // Collapse them so the engine never sees duplicate identities.
        let mut seen = std::collections::BTreeSet::new();
        packages.retain(|package| seen.insert(package.id.clone()));
        Ok(packages)
    }
    fn desktop_value(contents: &str, key: &str) -> Option<String> {
        contents
            .lines()
            .find_map(|line| line.strip_prefix(key).map(str::to_owned))
            .filter(|value| !value.is_empty())
    }
    /// Return the executable from an `Exec=` value when it is an absolute path,
    /// past a leading `env VAR=value …`. Field codes after it are ignored.
    fn exec_path(value: &str) -> Option<PathBuf> {
        desktop_exec::Command::parse(value)
            .map(|command| PathBuf::from(command.program))
            .filter(|path| path.is_absolute())
    }
    fn desktop_appimage_path(contents: &str) -> Option<PathBuf> {
        Self::desktop_value(contents, "TryExec=")
            .and_then(|value| {
                let path = PathBuf::from(&value);
                path.is_absolute()
                    .then_some(path)
                    .or_else(|| Self::exec_path(&value))
            })
            .or_else(|| {
                Self::desktop_value(contents, "Exec=").and_then(|value| Self::exec_path(&value))
            })
    }
    /// AppImages a Homebrew cask installed. Homebrew moves the file into its
    /// AppImage folder and leaves a symlink to it in the cask's installed
    /// version folder, as it does for macOS apps; those belong to Homebrew
    /// Casks, so this source must not offer to update or remove them.
    fn homebrew_appimages(&self) -> std::collections::BTreeSet<PathBuf> {
        let children = |dir: &Path| {
            fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .collect::<Vec<_>>()
        };
        self.caskrooms
            .iter()
            .flat_map(|caskroom| children(caskroom))
            .flat_map(|cask| children(&cask))
            .filter(|version| version.file_name().is_some_and(|name| name != ".metadata"))
            .flat_map(|version| children(&version))
            .filter(|link| fs::symlink_metadata(link).is_ok_and(|m| m.file_type().is_symlink()))
            .filter_map(|link| fs::canonicalize(link).ok())
            .collect()
    }
    fn external_entries(&self) -> Result<Vec<(Package, PathBuf)>, EngineError> {
        let entries = match fs::read_dir(&self.applications) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(Self::invalid(e.to_string())),
        };
        let homebrew = self.homebrew_appimages();
        Ok(entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "desktop"))
            .filter_map(|entry| {
                let desktop = entry.path();
                let contents = fs::read_to_string(&desktop).ok()?;
                let path = Self::desktop_appimage_path(&contents)?;
                let canonical = fs::canonicalize(path).ok()?;
                let metadata = fs::metadata(&canonical).ok()?;
                if !canonical.is_absolute()
                    || self.in_root(&canonical)
                    || homebrew.contains(&canonical)
                    || !metadata.is_file()
                    || metadata.uid() != self.uid
                {
                    return None;
                }
                let architecture = Self::type2(&canonical).ok()?;
                let display_name = Self::desktop_value(&contents, "Name=")
                    .unwrap_or_else(|| "External AppImage".into());
                // The AppImage's own version wins: an entry written at
                // install time goes stale once the app updates itself.
                let inside = self.contents(&canonical);
                let version = inside
                    .version
                    .clone()
                    .or_else(|| Self::desktop_value(&contents, "X-AppImage-Version="))
                    .unwrap_or_else(|| UNKNOWN_VERSION.into());
                // External entries keep their own desktop file, so its Icon=
                // resolves like any local entry; otherwise the AppImage's own.
                let icon = super::desktop_icon(None, &desktop).or_else(|| {
                    self.icon_for(&Self::external_icon_key(&canonical), &canonical, &inside)
                });
                Some((
                    Package {
                        id: PackageId {
                            backend: "appimage".into(),
                            name: canonical.display().to_string(),
                            architecture,
                            scope: self.scope(),
                            remote: None,
                            reference: None,
                        },
                        display_name,
                        // What the app says it is; else where the file is,
                        // outside PkgDeck's folder. Its page shows the file.
                        summary: inside
                            .comment
                            .clone()
                            .filter(|comment| !comment.trim().is_empty())
                            .unwrap_or_else(|| Self::shown_path(&canonical)),
                        installed_version: Some(version.clone()),
                        candidate_version: Some(version),
                        update: if Self::has_update_metadata(&canonical).ok()?
                            || inside.update_feed.is_some()
                        {
                            UpdateAvailability::Unknown
                        } else {
                            UpdateAvailability::Current
                        },
                        icon,
                        // The entry's desktop-id stem joins the shared
                        // namespace (e.g. an Audacity AppImage groups with
                        // an Audacity install from another manager).
                        component_ids: desktop
                            .file_stem()
                            .and_then(|stem| super::component_stem(&stem.to_string_lossy()))
                            .into_iter()
                            .collect(),
                        homepages: vec![],
                        // PkgDeck can take it over: Manage moves it in.
                        adopt_with: Some("appimage".into()),
                        waiting_until: None,
                    },
                    desktop,
                ))
            })
            .collect::<Vec<_>>())
    }
    fn external_icon_key(path: &Path) -> String {
        let hash = Sha256::digest(path.as_os_str().as_encoded_bytes());
        format!("external-{}", &hex::encode(hash)[..16])
    }
    /// Every desktop entry that starts the AppImage at `canonical`. Gear
    /// Lever and others often leave several.
    fn entries_for(&self, canonical: &Path) -> Vec<PathBuf> {
        fs::read_dir(&self.applications)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "desktop"))
            .filter(|path| {
                fs::read_to_string(path)
                    .ok()
                    .and_then(|contents| Self::desktop_appimage_path(&contents))
                    .and_then(|target| fs::canonicalize(target).ok())
                    .is_some_and(|target| target == canonical)
            })
            .collect()
    }
    /// Whether `path` is in PkgDeck's own folder, also when a link in
    /// either path names it another way (on macOS, /var is /private/var).
    fn in_root(&self, path: &Path) -> bool {
        path.starts_with(&self.root)
            || fs::canonicalize(path).is_ok_and(|path| {
                fs::canonicalize(&self.root).is_ok_and(|root| path.starts_with(root))
            })
    }
    /// The external AppImage at `path`, when PkgDeck lists it.
    fn external_at(&self, path: &Path) -> Option<PathBuf> {
        let canonical = fs::canonicalize(path).ok()?;
        self.external_entries()
            .ok()?
            .into_iter()
            .any(|(package, _)| Path::new(&package.id.name) == canonical)
            .then_some(canonical)
    }
    fn external_packages(&self) -> Result<Vec<Package>, EngineError> {
        Ok(self
            .external_entries()?
            .into_iter()
            .map(|(package, _)| package)
            .collect())
    }
    fn import(&self, id: &PackageId, cancel: &Cancellation) -> Result<(), EngineError> {
        if id
            .reference
            .as_deref()
            .is_some_and(|value| value.starts_with("artifact:appimage:"))
        {
            // An `artifact:` reference always stages or fails.
            let staged = crate::artifact::stage(id, cancel)?.expect("an artifact reference");
            let mut local = id.clone();
            local.name = staged.path().to_string_lossy().into_owned();
            local.reference = Some(Self::digest(staged.path(), cancel)?);
            return self.import(&local, cancel);
        }
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        if id.backend != "appimage"
            || id.scope
                != (Scope::Environment {
                    path: self.root.clone(),
                })
        {
            return Err(Self::invalid("expected an AppImage import path"));
        }
        let source = PathBuf::from(&id.name);
        if !source.is_absolute() || self.in_root(&source) {
            return Err(Self::invalid("expected an external absolute AppImage path"));
        }
        let architecture = Self::type2(&source)?;
        if architecture != id.architecture {
            return Err(Self::invalid("AppImage architecture changed during import"));
        }
        let digest = id.reference.as_deref().unwrap_or_default();
        Self::verify_digest(&source, digest, cancel)?;
        let taken_over = self.external_at(&source);
        // How its old entry started it (arguments, environment variables set
        // in Gear Lever, say) carries over to PkgDeck's entry.
        let carried = taken_over.as_ref().and_then(|original| {
            self.entries_for(original).iter().find_map(|entry| {
                Self::exec_line(entry).and_then(|exec| desktop_exec::Command::parse(&exec))
            })
        });
        let name = format!("pkgdeck-{digest}.AppImage");
        fs::create_dir_all(&self.root).map_err(|e| Self::invalid(e.to_string()))?;
        let destination = self.root.join(&name);
        fs::create_dir_all(&self.applications).map_err(|e| Self::invalid(e.to_string()))?;
        let entry = self
            .applications
            .join(format!("pkgdeck-{}.desktop", &name[8..72]));
        if Self::existing_import(&destination, &entry, digest)? {
            // PkgDeck already has this very file: the other copy still goes.
            return taken_over.map_or(Ok(()), |original| self.retire(&original));
        }
        let temporary = self.root.join(format!(
            ".pkgdeck-import-{}-{}-{digest}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let result = (|| {
            let mut input = fs::File::open(&source).map_err(|e| Self::invalid(e.to_string()))?;
            let mut output = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .map_err(|e| Self::invalid(e.to_string()))?;
            Self::copy_durably(&mut input, &mut output, cancel)?;
            drop(output);
            Self::verify_digest(&temporary, digest, cancel)?;
            Self::place(&temporary, &destination, |from, to| fs::hard_link(from, to))?;
            let fallback_name = source
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Imported AppImage");
            let contents = self.contents(&destination);
            // Another version of this app PkgDeck already manages gives way
            // to this one, which starts the way the latest of them did.
            let replaced = self.managed_copies(&contents, &architecture, &destination);
            let carried = carried.or_else(|| {
                replaced.first().and_then(|(_, old)| {
                    let old = old.file_name()?.to_str()?;
                    Self::exec_line(
                        &self
                            .applications
                            .join(format!("pkgdeck-{}.desktop", &old[8..72])),
                    )
                    .and_then(|exec| desktop_exec::Command::parse(&exec))
                })
            });
            let icon = self.icon_for(&format!("pkgdeck-{digest}"), &destination, &contents);
            let mut desktop =
                Self::desktop_entry(&destination, fallback_name, &contents, icon.as_deref());
            if let Some(carried) = &carried {
                let exec = carried.render(&Self::exec_program(&destination));
                desktop = desktop
                    .lines()
                    .map(|line| {
                        if line.starts_with("Exec=") {
                            format!("Exec={exec}\n")
                        } else {
                            format!("{line}\n")
                        }
                    })
                    .collect();
            }
            let file = match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&entry)
            {
                Ok(file) => file,
                Err(error) => {
                    let _ = fs::remove_file(&destination);
                    return Err(Self::invalid(format!("desktop entry failed: {error}")));
                }
            };
            match (|| {
                let mut file = file;
                file.write_all(desktop.as_bytes())?;
                file.sync_all()
            })() {
                Ok(()) => Ok(replaced),
                Err(error) => {
                    let _ = fs::remove_file(&entry);
                    let _ = fs::remove_file(&destination);
                    self.remove_icons(&format!("pkgdeck-{digest}"));
                    Err(Self::invalid(format!("desktop entry failed: {error}")))
                }
            }
        })();
        let _ = fs::remove_file(&temporary);
        // The oldest goes first, so the latest one's update source wins.
        for (_, old) in result?.iter().rev() {
            self.replace_managed(old, &name)?;
        }
        taken_over.map_or(Ok(()), |original| self.retire(&original))
    }
    /// An AppImage that was installed elsewhere moved in: its old file and
    /// desktop entries go, so it isn't listed twice.
    fn retire(&self, original: &Path) -> Result<(), EngineError> {
        for entry in self.entries_for(original) {
            let _ = fs::remove_file(entry);
        }
        fs::remove_file(original).map_err(|e| {
            Self::invalid(format!(
                "PkgDeck now manages this AppImage, but couldn't remove the old copy at {}: {e}",
                original.display()
            ))
        })?;
        self.remove_icons(&Self::external_icon_key(original));
        Ok(())
    }
    /// The raw `Exec=` value of a desktop entry's main group.
    fn exec_line(desktop: &Path) -> Option<String> {
        let contents = fs::read_to_string(desktop).ok()?;
        let mut in_group = false;
        contents.lines().find_map(|line| {
            if line.starts_with('[') {
                in_group = line.trim() == "[Desktop Entry]";
                return None;
            }
            in_group
                .then(|| line.strip_prefix("Exec="))
                .flatten()
                .map(str::to_owned)
        })
    }
    /// The menu entry and file of an installed AppImage, and whether PkgDeck
    /// manages it.
    fn entry_of(&self, id: &PackageId) -> Result<(PathBuf, PathBuf, bool), EngineError> {
        if Self::managed_name(&id.name) && id.scope == self.scope() {
            let entry = self
                .applications
                .join(format!("pkgdeck-{}.desktop", &id.name[8..72]));
            return Ok((entry, self.root.join(&id.name), true));
        }
        self.external_entries()?
            .into_iter()
            .find(|(package, _)| package.id == *id)
            .map(|(_, entry)| (entry, PathBuf::from(&id.name), false))
            .ok_or(EngineError::NotFound)
    }
    /// What the AppImage's menu entry starts, checked to be the AppImage.
    fn launch_command(&self, id: &PackageId) -> Result<(desktop_exec::Command, bool), EngineError> {
        let (entry, file, managed) = self.entry_of(id)?;
        let command = Self::exec_line(&entry)
            .and_then(|exec| desktop_exec::Command::parse(&exec))
            .ok_or_else(|| Self::invalid("its menu entry has no command PkgDeck can read"))?;
        let same = fs::canonicalize(&command.program)
            .ok()
            .zip(fs::canonicalize(&file).ok())
            .is_some_and(|(program, file)| program == file);
        if !same {
            return Err(Self::invalid(
                "its menu entry starts something other than this AppImage",
            ));
        }
        Ok((command, managed))
    }
    pub fn launch_settings(&self, id: &PackageId) -> Result<LaunchSettings, EngineError> {
        let (command, editable) = self.launch_command(id)?;
        Ok(LaunchSettings {
            arguments: command
                .arguments
                .iter()
                .map(|argument| desktop_exec::quote(argument))
                .collect::<Vec<_>>()
                .join(" "),
            environment: command.environment,
            editable,
        })
    }
    /// Change how an AppImage PkgDeck manages starts, from PkgDeck and from
    /// the app menu alike: its entry's `Exec=` line is rewritten.
    pub fn set_launch_settings(
        &self,
        id: &PackageId,
        arguments: &str,
        environment: &[(String, String)],
    ) -> Result<(), EngineError> {
        let (mut command, managed) = self.launch_command(id)?;
        if !managed {
            return Err(Self::invalid(
                "PkgDeck can change only AppImages it manages. Manage it first.",
            ));
        }
        if let Some((name, _)) = environment
            .iter()
            .find(|(name, value)| !desktop_exec::valid_name(name) || value.contains(['\n', '\r']))
        {
            return Err(Self::invalid(format!(
                "{name:?} can't be an environment variable"
            )));
        }
        command.arguments = desktop_exec::split(&arguments.replace(['\n', '\r'], " "))
            .ok_or_else(|| Self::invalid("the arguments have a quote that's never closed"))?;
        command.environment = environment.to_vec();
        let (entry, file, _) = self.entry_of(id)?;
        let exec = command.render(&Self::exec_program(&file));
        let contents = fs::read_to_string(&entry).map_err(|e| Self::invalid(e.to_string()))?;
        let mut in_group = false;
        let mut written = false;
        let updated: String = contents
            .lines()
            .map(|line| {
                if line.starts_with('[') {
                    in_group = line.trim() == "[Desktop Entry]";
                }
                if in_group && !written && line.starts_with("Exec=") {
                    written = true;
                    format!("Exec={exec}\n")
                } else {
                    format!("{line}\n")
                }
            })
            .collect();
        let temporary = entry.with_extension(format!("desktop.{}", std::process::id()));
        fs::write(&temporary, updated)
            .and_then(|()| fs::rename(&temporary, &entry))
            .map_err(|e| {
                let _ = fs::remove_file(&temporary);
                Self::invalid(format!("couldn't save its menu entry: {e}"))
            })
    }
    /// The file `id` starts from: where it is, its size, when it last
    /// changed, and whether it can start the usual way here.
    pub fn file(&self, id: &PackageId) -> Result<AppFile, EngineError> {
        let (_, path, managed) = self.entry_of(id)?;
        let metadata = fs::metadata(&path).map_err(|e| Self::invalid(e.to_string()))?;
        Ok(AppFile {
            without_fuse: Self::needs_fuse2(&path) && !self.has_fuse2(),
            bytes: metadata.len(),
            modified: metadata.mtime(),
            path,
            managed,
        })
    }
    /// Older AppImage runtimes load `libfuse.so.2` to mount themselves;
    /// newer ones carry what they need. The runtime is the part before the
    /// app's files, well within the first megabyte.
    fn needs_fuse2(path: &Path) -> bool {
        let mut start = Vec::new();
        fs::File::open(path)
            .and_then(|file| file.take(1 << 20).read_to_end(&mut start))
            .is_ok_and(|_| start.windows(12).any(|window| window == b"libfuse.so.2"))
    }
    fn has_fuse2(&self) -> bool {
        #[cfg(test)]
        if let Some(present) = self.fuse2 {
            return present;
        }
        Self::fuse2_under(Self::system_root(crate::host::Runtime::detect(
            &std::env::vars_os().collect(),
            Path::new("/.flatpak-info").exists(),
        )))
    }
    /// Where the system an AppImage starts on is. A Flatpak PkgDeck sees its
    /// runtime at /usr; the AppImage starts on the host, under /run/host.
    fn system_root(runtime: crate::host::Runtime) -> &'static Path {
        Path::new(if runtime == crate::host::Runtime::Flatpak {
            "/run/host"
        } else {
            "/"
        })
    }
    /// Whether `libfuse.so.2` is in the system whose root is `root`.
    fn fuse2_under(root: &Path) -> bool {
        FUSE2_LIBRARIES
            .iter()
            .any(|library| root.join(library.trim_start_matches('/')).exists())
    }
    /// Start the AppImage as its menu entry does, without files. It runs on
    /// its own, outside PkgDeck's sandbox when PkgDeck is a Flatpak. Without
    /// FUSE 2 an older AppImage can't mount itself, so it starts unpacked.
    pub fn launch(&self, id: &PackageId) -> Result<(), EngineError> {
        let (mut command, _) = self.launch_command(id)?;
        if self.file(id)?.without_fuse {
            command
                .environment
                .push(("APPIMAGE_EXTRACT_AND_RUN".into(), "1".into()));
        }
        Self::spawn(&command)
    }
    /// Saved GitHub projects, by managed file name.
    fn sources_file(&self) -> PathBuf {
        self.root.with_file_name("appimage-sources.json")
    }
    fn sources(&self) -> std::collections::BTreeMap<String, String> {
        fs::read(self.sources_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }
    fn github_source(&self, name: &str) -> Option<String> {
        self.sources().remove(name)
    }
    fn save_github_source(&self, name: &str, repository: Option<&str>) -> Result<(), EngineError> {
        let mut sources = self.sources();
        match repository {
            Some(repository) => sources.insert(name.to_owned(), repository.to_owned()),
            None => sources.remove(name),
        };
        let file = self.sources_file();
        let temporary = file.with_extension(format!("json.{}", std::process::id()));
        fs::create_dir_all(file.parent().unwrap_or(Path::new("/")))
            .and_then(|()| {
                fs::write(
                    &temporary,
                    serde_json::to_vec_pretty(&sources).unwrap_or_default(),
                )
            })
            .and_then(|()| fs::rename(&temporary, &file))
            .map_err(|e| {
                let _ = fs::remove_file(&temporary);
                Self::invalid(format!("couldn't save where it updates from: {e}"))
            })
    }
    pub fn update_source(&self, id: &PackageId) -> Result<UpdateSource, EngineError> {
        let (_, file, managed) = self.entry_of(id)?;
        Ok(UpdateSource {
            github: managed.then(|| self.github_source(&id.name)).flatten(),
            builtin: Self::has_update_metadata(&file).unwrap_or(false)
                || self.update_feed(&file).is_some(),
            editable: managed,
        })
    }
    /// Update an AppImage PkgDeck manages from a GitHub project's releases
    /// (`owner/name` or a link), or stop: an empty `github`.
    pub fn set_update_source(&self, id: &PackageId, github: &str) -> Result<(), EngineError> {
        let (_, _, managed) = self.entry_of(id)?;
        if !managed {
            return Err(Self::invalid(
                "PkgDeck can change only AppImages it manages. Manage it first.",
            ));
        }
        if github.trim().is_empty() {
            return self.save_github_source(&id.name, None);
        }
        let repository = appimage_github::repository(github)
            .ok_or_else(|| Self::invalid("that isn't a GitHub project (owner/name)"))?;
        self.save_github_source(&id.name, Some(&repository))
    }
    fn curl(&self) -> Result<PathBuf, EngineError> {
        #[cfg(test)]
        if let Some(curl) = &self.curl {
            return Ok(curl.clone());
        }
        Self::curl_on(&Host::current())
    }
    fn curl_on(host: &Host) -> Result<PathBuf, EngineError> {
        host.resolve("curl")?
            .ok_or_else(|| Self::invalid(crate::host::NO_CURL))
    }
    /// A project's releases, newest first. Answers are kept and reused for a
    /// while, and asked again with their ETag, which GitHub doesn't count.
    fn github_releases(
        &self,
        repository: &str,
        cancel: &Cancellation,
    ) -> Result<serde_json::Value, EngineError> {
        let cache = self.root.with_file_name("appimage-github");
        let file = cache.join(format!("{}.json", repository.replace('/', "__")));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let kept: Option<serde_json::Value> = fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        if let Some(kept) = kept.as_ref().filter(|kept| {
            kept["fetched"]
                .as_u64()
                .is_some_and(|fetched| now.saturating_sub(fetched) < GITHUB_REUSE_SECONDS)
        }) {
            return Ok(kept["releases"].clone());
        }
        fs::create_dir_all(&cache).map_err(|e| Self::invalid(e.to_string()))?;
        let stamp = format!("{}-{}", std::process::id(), now);
        let headers = cache.join(format!(".headers-{stamp}"));
        let body = cache.join(format!(".body-{stamp}"));
        let mut command = self.curl_https()?;
        command.args([
            "--max-filesize",
            "16777216",
            "--max-time",
            "30",
            "--header",
            "Accept: application/vnd.github+json",
            "--write-out",
            "%{http_code}",
        ]);
        if let Some(etag) = kept.as_ref().and_then(|kept| kept["etag"].as_str()) {
            command
                .arg("--header")
                .arg(format!("If-None-Match: {etag}"));
        }
        command
            .arg("--dump-header")
            .arg(&headers)
            .arg("--output")
            .arg(&body)
            .arg(format!(
                "https://api.github.com/repos/{repository}/releases?per_page=20"
            ));
        let result = process::run(
            command,
            Limits {
                timeout: std::time::Duration::from_secs(35),
                output_bytes: 1024,
            },
            cancel,
            false,
        );
        let header_text = fs::read_to_string(&headers).unwrap_or_default();
        let body_bytes = fs::read(&body).unwrap_or_default();
        let _ = fs::remove_file(&headers);
        let _ = fs::remove_file(&body);
        let result = result?;
        let status = String::from_utf8_lossy(&result.stdout).trim().to_owned();
        let releases = match (status.as_str(), kept) {
            ("304", Some(kept)) => kept["releases"].clone(),
            ("200", _) => serde_json::from_slice(&body_bytes)
                .map_err(|_| Self::invalid("GitHub's answer couldn't be read"))?,
            ("403" | "429", _) => {
                return Err(Self::invalid(
                    "GitHub is limiting how often PkgDeck can ask. It tries again later.",
                ))
            }
            ("404", _) => return Err(Self::invalid(format!("GitHub has no project {repository}"))),
            _ => return Err(Self::invalid(format!("GitHub didn't answer ({status})"))),
        };
        let etag = header_text.lines().rev().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("etag")
                .then(|| value.trim().to_owned())
        });
        let record = serde_json::json!({"fetched": now, "etag": etag, "releases": releases});
        let _ = fs::write(&file, serde_json::to_vec(&record).unwrap_or_default());
        Ok(releases)
    }
    /// Whether the project has a newer AppImage than the file at `path`: by
    /// version when both have one (in order when both read as versions),
    /// else by GitHub's checksum.
    fn github_check(
        &self,
        path: &Path,
        repository: &str,
        architecture: &str,
        cancel: &Cancellation,
    ) -> Result<(UpdateAvailability, Option<String>), EngineError> {
        let releases = self.github_releases(repository, cancel)?;
        let Some(asset) = appimage_github::newest(&releases, architecture) else {
            return Ok((UpdateAvailability::Unknown, None));
        };
        let theirs = appimage_github::plain_version(&asset.tag);
        let offered = Some(theirs.to_owned());
        if let Some(ours) = self.contents(path).version.clone() {
            let update = if appimage_github::newer(theirs, &ours) {
                UpdateAvailability::Available
            } else {
                UpdateAvailability::Current
            };
            return Ok((update, offered));
        }
        let Some(sha256) = asset.sha256 else {
            return Ok((UpdateAvailability::Unknown, None));
        };
        let update = if Self::digest(path, cancel)? == sha256 {
            UpdateAvailability::Current
        } else {
            UpdateAvailability::Available
        };
        Ok((update, offered))
    }
    /// Replace the managed file at `target` with the project's newest
    /// AppImage, checked against GitHub's checksum when it has one, and
    /// only if it is a Type 2 AppImage for the same computer.
    fn github_update(
        &self,
        target: &Path,
        repository: &str,
        architecture: &str,
        cancel: &Cancellation,
    ) -> Result<(), EngineError> {
        let releases = self.github_releases(repository, cancel)?;
        let asset = appimage_github::newest(&releases, architecture).ok_or_else(|| {
            Self::invalid(format!("{repository} has no AppImage for this computer"))
        })?;
        self.replace_with_download(
            target,
            DownloadAsset {
                url: &asset.url,
                name: &asset.name,
                size: asset.size,
                architecture,
            },
            cancel,
            |file| match &asset.sha256 {
                Some(sha256) => Self::verify_digest(file, sha256, cancel),
                None => Ok(()),
            },
        )
    }
    fn curl_https(&self) -> Result<std::process::Command, EngineError> {
        let mut command = std::process::Command::new(self.curl()?);
        command.args([
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "5",
        ]);
        Ok(command)
    }
    /// Downloads `asset.url` beside `target`, so the last step is a rename even when
    /// `target` is outside PkgDeck's folder, and replaces `target` if `verify`
    /// accepts the file and it's a Type 2 AppImage for the same computer.
    fn replace_with_download(
        &self,
        target: &Path,
        asset: DownloadAsset<'_>,
        cancel: &Cancellation,
        verify: impl FnOnce(&Path) -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        if asset.size > MAX_IMPORT_BYTES {
            return Err(Self::invalid("its newest AppImage is larger than 2 GiB"));
        }
        let temporary = target.with_file_name(format!(
            ".pkgdeck-update-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let result = (|| {
            let mut command = self.curl_https()?;
            command
                .args(["--fail", "--max-redirs", "5", "--max-filesize"])
                .arg(MAX_IMPORT_BYTES.to_string())
                .args(["--max-time", "1800", "--output"])
                .arg(&temporary)
                .arg(asset.url);
            // Only the exit code is read. A write is never timed out, so
            // curl's own --max-time is what ends a download that stalls.
            let result = process::run(command, Limits::default(), cancel, true)?;
            if result.code != Some(0) {
                return Err(Self::invalid(format!("downloading {} failed", asset.name)));
            }
            verify(&temporary)?;
            if Self::type2(&temporary)? != asset.architecture {
                return Err(Self::invalid(
                    "the new AppImage is for another kind of computer",
                ));
            }
            Self::place(&temporary, target, |from, to| fs::rename(from, to))
        })();
        let _ = fs::remove_file(&temporary);
        result
    }
    /// Where the Electron app at `path` lists its updates. AppImage's own
    /// update address wins when it has one.
    fn update_feed(&self, path: &Path) -> Option<Feed> {
        if Self::has_update_metadata(path).unwrap_or(false) {
            return None;
        }
        self.contents(path).update_feed.clone()
    }
    /// The newest release in an app's feed. Links are read as they are:
    /// GitHub serves these files without counting them against a limit.
    fn feed_release(
        &self,
        feed: &Feed,
        architecture: &str,
        cancel: &Cancellation,
    ) -> Result<appimage_electron::Release, EngineError> {
        let mut command = self.curl_https()?;
        command
            .args(["--fail", "--max-filesize", "1048576", "--max-time", "20"])
            .arg(feed.url(architecture));
        let result = process::run(
            command,
            Limits {
                timeout: std::time::Duration::from_secs(25),
                output_bytes: 1024 * 1024,
            },
            cancel,
            false,
        )?;
        if result.code != Some(0) {
            return Err(ExecutionError::Failed(result).into());
        }
        feed.release(&String::from_utf8_lossy(&result.stdout))
            .ok_or_else(|| Self::invalid("the app's list of updates couldn't be read"))
    }
    /// Whether the feed offers a newer release than the file at `path`, and
    /// its version. A file that names no version can't be compared.
    fn feed_check(
        &self,
        path: &Path,
        feed: &Feed,
        architecture: &str,
        cancel: &Cancellation,
    ) -> Result<(UpdateAvailability, String), EngineError> {
        let release = self.feed_release(feed, architecture, cancel)?;
        let update = match &self.contents(path).version {
            Some(ours) if appimage_github::newer(&release.version, ours) => {
                UpdateAvailability::Available
            }
            Some(_) => UpdateAvailability::Current,
            None => UpdateAvailability::Unknown,
        };
        Ok((update, release.version))
    }
    fn feed_update(
        &self,
        target: &Path,
        feed: &Feed,
        architecture: &str,
        cancel: &Cancellation,
    ) -> Result<(), EngineError> {
        let release = self.feed_release(feed, architecture, cancel)?;
        self.replace_with_download(
            target,
            DownloadAsset {
                url: &release.url,
                name: &release.name,
                size: release.size,
                architecture,
            },
            cancel,
            |file| {
                use base64::Engine;
                let digest = Self::hash_bounded::<sha2::Sha512>(file, MAX_IMPORT_BYTES, cancel)?;
                if base64::engine::general_purpose::STANDARD.encode(digest) == release.sha512 {
                    Ok(())
                } else {
                    Err(Self::invalid(
                        "the download doesn't match the checksum its app published",
                    ))
                }
            },
        )
    }
    fn updater(&self) -> Result<PathBuf, EngineError> {
        #[cfg(test)]
        if let Some(updater) = &self.updater {
            return Ok(updater.clone());
        }
        let executable = std::env::current_exe().map_err(|e| Self::invalid(e.to_string()))?;
        Self::updater_beside(&executable)
    }
    /// The updater bundled with the PkgDeck at `executable`, in the
    /// `lib/pkgdeck` folder beside its `bin` folder.
    fn updater_beside(executable: &Path) -> Result<PathBuf, EngineError> {
        let helper = executable
            .parent()
            .and_then(Path::parent)
            .map(|root| root.join("lib/pkgdeck/appimageupdatetool.AppImage"))
            .ok_or_else(|| Self::invalid("cannot locate bundled AppImage updater"))?;
        helper
            .is_file()
            .then_some(helper)
            .ok_or_else(|| Self::invalid("bundled AppImage updater is unavailable"))
    }
    /// Metadata identifies the update source, not whether it has a newer file.
    /// Only the bundled updater's read-only probe can establish availability.
    fn check_update(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<UpdateAvailability, EngineError> {
        let Ok(updater) = self.updater() else {
            return Ok(UpdateAvailability::Unknown);
        };
        let mut command = std::process::Command::new(updater);
        command.args(["--appimage-extract-and-run", "--check-for-update", "--"]);
        command.arg(path);
        let result = process::run(
            command,
            Limits {
                timeout: std::time::Duration::from_secs(60),
                output_bytes: Limits::default().output_bytes,
            },
            cancel,
            false,
        )?;
        match result.code {
            Some(0) => Ok(UpdateAvailability::Current),
            Some(1) => Ok(UpdateAvailability::Available),
            _ => Err(ExecutionError::Failed(result).into()),
        }
    }
    fn update(&self, id: &PackageId, cancel: &Cancellation) -> Result<(), EngineError> {
        let managed = Self::managed_name(&id.name) && id.scope == self.scope();
        if let Some(repository) = managed.then(|| self.github_source(&id.name)).flatten() {
            return self.github_update(
                &self.root.join(&id.name),
                &repository,
                &id.architecture,
                cancel,
            );
        }
        let target = if managed {
            self.root.join(&id.name)
        } else {
            self.external_entries()?
                .into_iter()
                .find(|(package, _)| package.id == *id)
                .map(|(_, _)| PathBuf::from(&id.name))
                .ok_or(EngineError::NotFound)?
        };
        if let Some(feed) = self.update_feed(&target) {
            return self.feed_update(&target, &feed, &id.architecture, cancel);
        }
        let mut command = std::process::Command::new(self.updater()?);
        command.args([
            "--appimage-extract-and-run",
            "--overwrite",
            "--remove-old",
            "--",
        ]);
        command.arg(target);
        let result = process::run(
            command,
            Limits {
                timeout: std::time::Duration::from_secs(600),
                output_bytes: 32 * 1024 * 1024,
            },
            cancel,
            true,
        )?;
        if result.code == Some(0) {
            Ok(())
        } else {
            Err(ExecutionError::Failed(result).into())
        }
    }
}

impl Backend for AppImage {
    fn id(&self) -> &str {
        "appimage"
    }
    fn capabilities(&self) -> &[Capability] {
        CAPABILITIES
    }
    fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        #[cfg(not(target_os = "linux"))]
        return Ok(Availability::Unavailable("AppImage requires Linux".into()));
        #[cfg(target_os = "linux")]
        Ok(Availability::Available)
    }
    fn search(&mut self, query: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        let source = PathBuf::from(query);
        if source.is_absolute() && source.symlink_metadata().is_ok() {
            let architecture = Self::type2(&source)?;
            let digest = Self::digest(&source, cancel)?;
            let destination = self.root.join(format!("pkgdeck-{digest}.AppImage"));
            let desktop = self.applications.join(format!("pkgdeck-{digest}.desktop"));
            let already_imported = Self::existing_import(&destination, &desktop, &digest)?;
            let contents = self.contents(&source);
            Self::opened()
                .lock()
                .unwrap()
                .insert(digest.clone(), contents.clone());
            let icon = self.icon_for(&format!("pkgdeck-{digest}"), &source, &contents);
            let version = contents.version.clone();
            return Ok(vec![Package {
                id: PackageId {
                    backend: "appimage".into(),
                    name: query.into(),
                    architecture,
                    scope: Scope::Environment {
                        path: self.root.clone(),
                    },
                    remote: None,
                    reference: Some(digest),
                },
                display_name: contents.name.clone().unwrap_or_else(|| {
                    source
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("AppImage")
                        .into()
                }),
                summary: contents.comment.clone().unwrap_or_default(),
                installed_version: already_imported
                    .then(|| version.clone().unwrap_or_else(|| UNKNOWN_VERSION.into())),
                candidate_version: version,
                update: UpdateAvailability::Unknown,
                icon,
                component_ids: vec![],
                homepages: vec![],
                // Already installed some other way: PkgDeck would move it in.
                adopt_with: self.external_at(&source).map(|_| "appimage".into()),
                waiting_until: None,
            }]);
        }
        let query = query.to_ascii_lowercase();
        Ok(self
            .installed_packages()?
            .into_iter()
            .filter(|p| {
                p.id.name.to_ascii_lowercase().contains(&query)
                    || p.display_name.to_ascii_lowercase().contains(&query)
            })
            .collect())
    }
    fn installed(&mut self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        let mut packages = self.installed_packages()?;
        // Check AppImage update feeds / GitHub releases concurrently so N
        // installed AppImages don't pay N sequential network round-trips.
        let checked = super::parallel_map(&packages, 6, cancel, |package| {
            if package.update != UpdateAvailability::Unknown {
                return Ok((package.update.clone(), package.candidate_version.clone()));
            }
            let managed = Self::managed_name(&package.id.name);
            let path = if managed {
                self.root.join(&package.id.name)
            } else {
                PathBuf::from(&package.id.name)
            };
            let mut candidate = package.candidate_version.clone();
            let update = match managed
                .then(|| self.github_source(&package.id.name))
                .flatten()
            {
                // GitHub not answering leaves it unknown, never the list.
                Some(repository) => {
                    let (update, offered) = self
                        .github_check(&path, &repository, &package.id.architecture, cancel)
                        .unwrap_or((UpdateAvailability::Unknown, None));
                    if update == UpdateAvailability::Available {
                        // The version on offer, when GitHub names one.
                        candidate = offered.or(candidate);
                    }
                    update
                }
                None => match self.update_feed(&path) {
                    Some(feed) => {
                        match self.feed_check(&path, &feed, &package.id.architecture, cancel) {
                            Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
                            Ok((update, offered)) => {
                                if update == UpdateAvailability::Available {
                                    candidate = Some(offered);
                                }
                                update
                            }
                            Err(_) => UpdateAvailability::Unknown,
                        }
                    }
                    // A failed check leaves it unknown too; only cancelling stops the list.
                    None => match self.check_update(&path, cancel) {
                        Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
                        result => result.unwrap_or(UpdateAvailability::Unknown),
                    },
                },
            };
            Ok((update, candidate))
        })?;
        for (package, (update, candidate)) in packages.iter_mut().zip(checked) {
            package.update = update;
            package.candidate_version = candidate;
        }
        Ok(packages)
    }
    fn details(&mut self, id: &PackageId, _: &Cancellation) -> Result<PackageDetails, EngineError> {
        let package = self
            .installed_packages()?
            .into_iter()
            .find(|p| p.id == *id)
            .ok_or(EngineError::NotFound)?;
        let path = if Self::managed_name(&package.id.name) {
            self.root.join(&package.id.name)
        } else {
            PathBuf::from(&package.id.name)
        };
        Ok(PackageDetails {
            description: self.contents(&path).comment.clone().unwrap_or_default(),
            homepage: None,
            dependencies: vec![],
            package,
            data: None,
        })
    }
    /// Installing an AppImage that's already installed some other way moves
    /// it in, and one of an app PkgDeck already manages replaces that copy;
    /// say so, so either is reviewed before it happens.
    fn operation_plan(
        &mut self,
        operation: &Operation,
        _: &Cancellation,
    ) -> Result<Option<TransactionPlan>, EngineError> {
        let Operation::Install(id) = operation else {
            return Ok(None);
        };
        let source = Path::new(&id.name);
        // One opened from a link was read when it was opened.
        let downloaded = id
            .reference
            .as_deref()
            .and_then(|reference| reference.strip_prefix("artifact:appimage:"))
            .and_then(|reference| reference.split(':').next());
        if id.scope != self.import_scope() || (downloaded.is_none() && !source.is_absolute()) {
            return Ok(None);
        }
        let original = downloaded
            .is_none()
            .then(|| self.external_at(source))
            .flatten();
        let contents = match downloaded {
            Some(digest) => match Self::opened().lock().unwrap().get(digest).cloned() {
                Some(contents) => contents,
                None => return Ok(None),
            },
            None => self.contents(original.as_deref().unwrap_or(source)),
        };
        let digest = downloaded.unwrap_or(id.reference.as_deref().unwrap_or_default());
        let destination = self.root.join(format!("pkgdeck-{digest}.AppImage"));
        let replaced = self.managed_copies(&contents, &id.architecture, &destination);
        if original.is_none() && replaced.is_empty() {
            return Ok(None);
        }
        let name = contents.name.clone().unwrap_or_else(|| {
            source
                .file_name()
                .unwrap_or(source.as_os_str())
                .to_string_lossy()
                .into_owned()
        });
        let mut notes = vec![];
        let mut changes = vec![];
        if let Some(original) = &original {
            notes.push(format!(
                "Moves {} into PkgDeck's folder and replaces its menu entries.",
                Self::shown_path(original)
            ));
            changes.push(PlannedChange {
                action: PlannedAction::Install,
                name: name.clone(),
                installed_version: None,
                candidate_version: contents.version.clone(),
            });
        }
        for (_, old) in &replaced {
            notes.push(format!(
                "Replaces the {name} PkgDeck already has at {}, keeping how it starts and where it updates from.",
                Self::shown_path(old)
            ));
            changes.push(PlannedChange {
                action: PlannedAction::Remove,
                name: name.clone(),
                installed_version: self.contents(old).version.clone(),
                candidate_version: None,
            });
        }
        Ok(Some(TransactionPlan {
            operation: operation.clone(),
            native_preview: notes.join(" "),
            changes,
            download_bytes: None,
            disk_bytes: None,
            restart_required: None,
            adopts: original,
        }))
    }
    /// Copies of an app PkgDeck already manages, installed some other way
    /// (left in Downloads with a menu entry, or by Gear Lever): each can go.
    fn cleanup(&mut self, cancel: &Cancellation) -> Result<Vec<CleanupItem>, EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        let packages = self.installed_packages()?;
        let plain = |name: &str| name.to_lowercase().replace([' ', '-', '_', '.'], "");
        let managed: std::collections::BTreeSet<String> = packages
            .iter()
            .filter(|package| Self::managed_name(&package.id.name))
            .map(|package| plain(&package.display_name))
            .collect();
        // Older copies of an app PkgDeck manages, installed before it
        // replaced them on install: the latest one stays.
        let older = packages
            .iter()
            .filter(|package| Self::managed_name(&package.id.name))
            .filter_map(|package| {
                let path = self.root.join(&package.id.name);
                let installed = fs::metadata(&path).ok()?.modified().ok()?;
                let latest = self
                    .managed_copies(&self.contents(&path), &package.id.architecture, &path)
                    .into_iter()
                    .next()?;
                (latest > (installed, path.clone())).then(|| CleanupItem {
                    id: CleanupId {
                        backend: "appimage".into(),
                        key: package.id.name.clone(),
                    },
                    kind: CleanupKind::DuplicateCopy,
                    title: format!("Older copy of {}", package.display_name),
                    summary: format!(
                        "PkgDeck has a newer copy of {}. This one and its menu entry can go.",
                        package.display_name
                    ),
                    preview: format!("Removes {} and its menu entry.", Self::shown_path(&path)),
                    bytes: Some(crate::disk::usage(&path, cancel)),
                    restorable: false,
                })
            })
            .collect::<Vec<_>>();
        Ok(packages
            .iter()
            .filter(|package| {
                !Self::managed_name(&package.id.name)
                    && !package.display_name.is_empty()
                    && managed.contains(&plain(&package.display_name))
            })
            .map(|package| {
                let path = Self::shown_path(Path::new(&package.id.name));
                CleanupItem {
                    id: CleanupId {
                        backend: "appimage".into(),
                        key: package.id.name.clone(),
                    },
                    kind: CleanupKind::DuplicateCopy,
                    title: format!("Extra copy of {}", package.display_name),
                    summary: format!(
                        "PkgDeck already manages {}. This copy and its menu entries can go.",
                        package.display_name
                    ),
                    preview: format!("Removes {path} and its menu entries."),
                    bytes: Some(crate::disk::usage(Path::new(&package.id.name), cancel)),
                    restorable: false,
                }
            })
            .chain(older)
            .collect())
    }
    fn execute(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        // Only a copy that's still an extra one goes, checked again now.
        if let Operation::Clean(id) = operation {
            let extra = self.cleanup(cancel)?.into_iter().any(|item| item.id == *id);
            let package = self
                .installed_packages()?
                .into_iter()
                .find(|package| extra && package.id.name == id.key)
                .ok_or(EngineError::NotFound)?;
            return self.execute(&Operation::Remove(package.id), cancel, progress);
        }
        match operation {
            Operation::Install(id) => {
                progress(Progress::Message(
                    "Importing the AppImage without running it…".into(),
                ));
                self.import(id, cancel)?;
            }
            Operation::Remove(id)
                if id.backend == "appimage"
                    && id.scope == self.scope()
                    && Self::managed_name(&id.name) =>
            {
                progress(Progress::Message(
                    "Removing the AppImage and its desktop entry…".into(),
                ));
                self.remove_managed(&id.name)?;
            }
            Operation::Remove(id)
                if id.backend == "appimage" && id.scope == self.scope() && id.remote.is_none() =>
            {
                let (package, desktop) = self
                    .external_entries()?
                    .into_iter()
                    .find(|(package, _)| package.id == *id)
                    .ok_or(EngineError::NotFound)?;
                progress(Progress::Message(format!(
                    "Removing external AppImage {} and its desktop entry…",
                    package.display_name
                )));
                // Other entries for the same file (Gear Lever leaves several),
                // found while the file still exists.
                let others = self.entries_for(Path::new(&id.name));
                fs::remove_file(&id.name).map_err(|e| Self::invalid(e.to_string()))?;
                fs::remove_file(&desktop).map_err(|e| Self::invalid(e.to_string()))?;
                for other in others.into_iter().filter(|other| *other != desktop) {
                    let _ = fs::remove_file(other);
                }
                self.remove_icons(&Self::external_icon_key(Path::new(&id.name)));
            }
            Operation::Upgrade(id) if id.backend == "appimage" => {
                progress(Progress::Message(
                    "Updating the AppImage with its built-in updater…".into(),
                ));
                self.update(id, cancel)?;
            }
            Operation::UpgradeAll { backend } if backend == "appimage" => {
                for package in self.installed(cancel)? {
                    if package.update == UpdateAvailability::Available {
                        self.update(&package.id, cancel)?;
                    }
                }
            }
            _ => return Err(Self::invalid("foreign or unsupported AppImage operation")),
        }
        Ok(OperationOutcome::default())
    }
}

#[cfg(test)]
#[path = "appimage_tests.rs"]
mod tests;
