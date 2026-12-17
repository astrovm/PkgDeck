//! Sanitized host execution boundary, including the Flatpak host bridge.
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::process::{self, Cancellation, Completion, ExecutionError, Limits};
use crate::spawn::Launch;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Runtime {
    Native,
    AppImage,
    Flatpak,
    Snap,
}

impl Runtime {
    /// The runtime this program runs in.
    pub fn detect(env: &BTreeMap<OsString, OsString>, flatpak_info: bool) -> Self {
        Self::detect_for(env, flatpak_info, std::env::current_exe().ok().as_deref())
    }
    /// [`detect`](Self::detect) for the program at `executable`. Everything
    /// an AppImage starts inherits its variables, such as a terminal and
    /// what runs in it, so they only count when this program is inside the
    /// AppImage's folder.
    pub fn detect_for(
        env: &BTreeMap<OsString, OsString>,
        flatpak_info: bool,
        executable: Option<&Path>,
    ) -> Self {
        // A variable that is set but empty names no package, and every path
        // starts with the empty path.
        let named = |name: &str| {
            env.get(&OsString::from(name))
                .filter(|value| !value.is_empty())
        };
        let appdir = named("APPDIR")
            .map(PathBuf::from)
            .map(|dir| fs::canonicalize(&dir).unwrap_or(dir));
        if named("SNAP").is_some() {
            Self::Snap
        } else if flatpak_info || named("FLATPAK_ID").is_some() {
            Self::Flatpak
        } else if appdir
            .zip(executable)
            .is_some_and(|(dir, executable)| executable.starts_with(dir))
        {
            Self::AppImage
        } else {
            Self::Native
        }
    }

    /// Whether host tools and their files are seen as they are, so their
    /// answers can be kept: true outside a sandbox.
    pub fn sees_host_files(self) -> bool {
        matches!(self, Self::Native | Self::AppImage)
    }
}

/// Standard system PATH used when spawning privileged helpers.
pub(crate) const SYSTEM_PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";

/// A snapshot of the invoking user's environment, stripped of packaging/runtime injection.
#[derive(Clone, Debug)]
pub struct Host {
    pub runtime: Runtime,
    env: BTreeMap<OsString, OsString>,
    excluded: Vec<PathBuf>,
    #[cfg(target_os = "linux")]
    portal: crate::portal::Portal,
}

/// Why a download can't start.
pub const NO_CURL: &str = "PkgDeck needs curl to download this, and curl isn't installed";
/// Why a write refuses to start when the frontend itself runs as root.
pub const ROOT_REFUSAL: &str = "PkgDeck can't make changes when it runs as root. Run it as your normal user; it asks for permission when needed.";

/// Writes refuse to run as root (see [`ROOT_REFUSAL`]).
pub(crate) fn refuse_root(write: bool) -> Result<(), ExecutionError> {
    refuse_root_as(write, rustix::process::geteuid().is_root())
}
fn refuse_root_as(write: bool, root: bool) -> Result<(), ExecutionError> {
    if write && root {
        return Err(ExecutionError::RunsAsRoot);
    }
    Ok(())
}

/// How long a package manager may take to answer a read.
fn read_timeout(executable: &str, args: &[OsString]) -> std::time::Duration {
    // A firmware metadata refresh downloads the whole catalog.
    let fwupd_refresh = executable == "fwupdmgr" && args.iter().any(|arg| arg == "refresh");
    if executable == "softwareupdate" || fwupd_refresh {
        // Their listings ask remote servers and can take minutes.
        std::time::Duration::from_secs(300)
    } else if matches!(executable, "snap" | "fwupdmgr" | "zypper" | "dnf") {
        // zypper and DNF rebuild their package cache on the first read
        // after a change, which takes seconds on a slow computer.
        std::time::Duration::from_secs(60)
    } else {
        Limits::default().timeout
    }
}

/// A cancellation marker belongs to one job, shared by all its brew calls.
pub(crate) struct AskpassRun(PathBuf);
impl AskpassRun {
    fn create_in(parent: &Path) -> std::io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        let mut attempt = 0u64;
        loop {
            let path = parent.join(format!("pkgdeck-askpass-{}-{attempt}", std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => attempt += 1,
                Err(error) => return Err(error),
            }
        }
    }
}
impl Drop for AskpassRun {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Points sudo at the password dialog bundled with the macOS app, so a
/// Homebrew cask that needs administrator access (Docker Desktop removing
/// its helper tools, for one) can ask for the password without a terminal.
/// A prompt the person set up themselves wins; other builds have no helper.
fn use_askpass(
    env: &mut BTreeMap<OsString, OsString>,
    executable: Option<&Path>,
    cancel: &Cancellation,
) -> Result<(), ExecutionError> {
    let helper = executable
        .and_then(Path::parent)
        .and_then(Path::parent)
        .map(|contents| contents.join("Resources/pkgdeck-askpass"))
        .filter(|helper| helper.is_file());
    if let Some(helper) = helper.filter(|_| !env.contains_key(&OsString::from("SUDO_ASKPASS"))) {
        let run = cancel
            .askpass
            .get_or_init(|| {
                AskpassRun::create_in(&std::env::temp_dir()).map_err(ExecutionError::from)
            })
            .as_ref()
            .map_err(Clone::clone)?;
        env.insert("SUDO_ASKPASS".into(), helper.into_os_string());
        // Homebrew removes ordinary variables before cask system_command.
        // Its HOMEBREW_ namespace survives all the way through sudo -A.
        env.insert(
            "HOMEBREW_PKGDECK_ASKPASS_DIR".into(),
            run.0.clone().into_os_string(),
        );
    }
    Ok(())
}

/// What Homebrew's curl reads through `HOMEBREW_CURLRC`. Homebrew sets curl no
/// connection limit, so one address that never answers held `brew update` for
/// about 75 s on a network with broken IPv6, against under 6 s with this.
const BREW_CURL_CONFIG: &str = "connect-timeout = 5\n";

/// Points Homebrew's curl at [`BREW_CURL_CONFIG`], kept in `folder`. Homebrew
/// goes on without it if the file can't be saved. A file with another name
/// the person set in `brew.env` still wins, as Homebrew reads that last.
fn use_brew_curl_config(env: &mut BTreeMap<OsString, OsString>, folder: Option<PathBuf>) {
    let Some(file) = folder
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join("homebrew-curlrc"))
    else {
        return;
    };
    if save_brew_curl_config(&file).is_ok() {
        env.insert("HOMEBREW_CURLRC".into(), file.into_os_string());
    }
}

/// Saves the file under a name of its own first, so a brew already running
/// never reads half of it.
fn save_brew_curl_config(file: &Path) -> std::io::Result<()> {
    if std::fs::read(file).is_ok_and(|saved| saved == BREW_CURL_CONFIG.as_bytes()) {
        return Ok(());
    }
    std::fs::create_dir_all(file.parent().unwrap_or(file))?;
    let unique = format!(
        "partial-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    );
    let partial = file.with_extension(unique);
    std::fs::write(&partial, BREW_CURL_CONFIG)?;
    std::fs::rename(&partial, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&partial);
    })
}

pub const BACKENDS: &[(&str, &str)] = &[
    ("APT", "apt-get"),
    ("DNF", "dnf"),
    ("Pacman", "pacman"),
    ("Zypper", "zypper"),
    ("apk", "apk"),
    ("XBPS", "xbps-install"),
    ("MacPorts", "port"),
    ("Nix", "nix"),
    ("Flatpak", "flatpak"),
    ("Snap", "snap"),
    ("Firmware (fwupd)", "fwupdmgr"),
    ("Mac App Store (mas)", "mas"),
    ("Homebrew", "brew"),
    ("Docker", "docker"),
    ("Podman", "podman"),
    ("Toolbx", "toolbox"),
    ("Distrobox", "distrobox"),
    ("Cargo", "cargo"),
    ("rustup", "rustup"),
    ("Go", "go"),
    (".NET", "dotnet"),
    ("npm", "npm"),
    ("pnpm", "pnpm"),
    ("Bun", "bun"),
    ("pip (virtual environment)", "pip3"),
    ("pipx", "pipx"),
    ("uv", "uv"),
    ("mise", "mise"),
    ("pixi", "pixi"),
    ("conda", "conda"),
    ("Composer", "composer"),
    ("RubyGems", "gem"),
];

fn repository_install_args(
    source: &Path,
    backend: &str,
    suffix: &str,
    digest: &str,
) -> Result<Vec<OsString>, ExecutionError> {
    if !source.is_absolute()
        || !source.is_file()
        || digest.len() != 64
        || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(ExecutionError::Invalid("invalid repository file".into()));
    }
    let directory = match (backend, suffix) {
        ("apt", "sources" | "list") => "/etc/apt/sources.list.d",
        ("dnf", "repo") => "/etc/yum.repos.d",
        ("zypper", "repo") => "/etc/zypp/repos.d",
        _ => {
            return Err(ExecutionError::Invalid(
                "unsupported repository format".into(),
            ));
        }
    };
    let destination = Path::new(directory).join(format!("pkgdeck-{digest}.{suffix}"));
    Ok(vec![
        "--mode=0644".into(),
        "--no-target-directory".into(),
        "--".into(),
        source.as_os_str().to_os_string(),
        destination.as_os_str().to_os_string(),
    ])
}

impl Host {
    pub fn current() -> Self {
        let mut env = std::env::vars_os().collect();
        let runtime = Runtime::detect(&env, Path::new("/.flatpak-info").exists());
        if runtime == Runtime::Flatpak {
            // Never reinterpret sandbox HOME/XDG/PATH as host configuration.
            env = flatpak_host_environment().unwrap_or_default();
        }
        Self::new(runtime, env)
    }

    pub fn new(runtime: Runtime, source: BTreeMap<OsString, OsString>) -> Self {
        let excluded = ["APPDIR", "SNAP"]
            .into_iter()
            .filter_map(|name| source.get(&OsString::from(name)))
            .map(PathBuf::from)
            .map(|path| fs::canonicalize(&path).unwrap_or(path))
            // An empty variable names no folder. Every path starts with
            // the empty path, so it would exclude them all.
            .filter(|path| path.is_absolute())
            .collect::<Vec<_>>();
        let mut env = BTreeMap::new();
        // No LD_*, PYTHONPATH, NODE_OPTIONS, APT_CONFIG, shell startup files,
        // or Qt plugin variables are inherited by host tools.
        // The second list carries explicit manager homes/selections only.
        for name in [
            "HOME",
            "USER",
            "LOGNAME",
            "TERM",
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "XAUTHORITY",
            "DBUS_SESSION_BUS_ADDRESS",
            "XDG_RUNTIME_DIR",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_DATA_DIRS",
            "XDG_CACHE_HOME",
            "XDG_STATE_HOME",
            "SSH_AUTH_SOCK",
            "VIRTUAL_ENV",
            "PIPX_HOME",
            "PIPX_BIN_DIR",
            "UV_TOOL_DIR",
            "MISE_DATA_DIR",
            "MISE_CONFIG_DIR",
            "MISE_GLOBAL_CONFIG_FILE",
            "MISE_INSTALLS_DIR",
            "MISE_STATE_DIR",
            "MISE_CACHE_DIR",
            // Go and .NET: where their tools install and which proxy to use.
            "GOBIN",
            "GOPATH",
            "GOROOT",
            "GOPROXY",
            "DOTNET_ROOT",
            "DOTNET_CLI_HOME",
            // Build caches that Clean empties, when moved.
            "GOCACHE",
            "GOMODCACHE",
            "GRADLE_USER_HOME",
            "YARN_CACHE_FOLDER",
            "SCCACHE_DIR",
            "PIP_CACHE_DIR",
            // Where Hugging Face keeps models, and Android its SDK and
            // emulators, for the cleanup tasks that look there.
            "HF_HOME",
            "HF_HUB_CACHE",
            "ANDROID_HOME",
            "ANDROID_SDK_ROOT",
            "ANDROID_USER_HOME",
            "ANDROID_AVD_HOME",
            // A custom Homebrew location (command ownership) and cache
            // (when cached Homebrew listings expire).
            "HOMEBREW_PREFIX",
            "HOMEBREW_CACHE",
            // pixi and the conda family: their homes, and the manager a
            // `conda init` shell names.
            "PIXI_HOME",
            "CONDA_EXE",
            "MAMBA_EXE",
            "MAMBA_ROOT_PREFIX",
            "CONDARC",
            "CONDA_ENVS_PATH",
            "CONDA_PKGS_DIRS",
            // pnpm refuses global commands when PNPM_HOME is set in the
            // session but missing here; Cargo and Bun read theirs too.
            "PNPM_HOME",
            // Node version managers, where they keep node, npm and pnpm.
            "FNM_DIR",
            "NVM_DIR",
            "VOLTA_HOME",
            "ASDF_DATA_DIR",
            "NODENV_ROOT",
            "CARGO_HOME",
            "RUSTUP_HOME",
            "BUN_INSTALL",
            "COMPOSER_HOME",
            "GEM_HOME",
            "CODEX_HOME",
            "CODEX_INSTALL_DIR",
            "CLAUDE_CONFIG_DIR",
            "GROK_BIN_DIR",
            "AVM_HOME",
            "FOUNDRY_DIR",
            "CUA_HOME",
            "CUA_DRIVER_RS_HOME",
            "DISABLE_UPDATES",
            // Oh My Zsh's checkout and its custom plugins and themes.
            "ZSH",
            "ZSH_CUSTOM",
        ] {
            if let Some(value) = source.get(&OsString::from(name)) {
                env.insert(name.into(), value.clone());
            }
        }
        // A first `dotnet` run would otherwise print a welcome banner, send
        // telemetry, create an HTTPS development certificate and edit the
        // user's PATH setup, none of which a tool listing should do.
        for (name, value) in [
            ("DOTNET_CLI_TELEMETRY_OPTOUT", "1"),
            ("DOTNET_NOLOGO", "1"),
            ("DOTNET_GENERATE_ASPNET_CERTIFICATE", "false"),
            ("DOTNET_ADD_GLOBAL_TOOLS_TO_PATH", "false"),
            // Git fails instead of waiting for a password nobody can type.
            ("GIT_TERMINAL_PROMPT", "0"),
        ] {
            env.insert(name.into(), value.into());
        }
        let path = source
            .get(&OsString::from("PATH"))
            .cloned()
            .unwrap_or_else(|| {
                "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into()
            });
        let dirs: Vec<_> = std::env::split_paths(&path)
            .filter(|p| p.is_absolute() && !excluded.iter().any(|root| p.starts_with(root)))
            .collect();
        env.insert(
            "PATH".into(),
            std::env::join_paths(dirs).expect("PATH entries came from split_paths"),
        );
        env.insert("LC_ALL".into(), "C".into());
        env.insert("LANG".into(), "C".into());
        Self {
            runtime,
            env,
            excluded,
            #[cfg(target_os = "linux")]
            portal: crate::portal::Portal::session(),
        }
    }

    /// Fake the host: host commands run `bridge` here, with the arguments
    /// `flatpak-spawn --host` would get. A missing one means no host.
    #[cfg(test)]
    #[cfg(target_os = "linux")]
    pub(crate) fn set_bridge_for_tests(&mut self, bridge: &Path) {
        self.portal = crate::portal::fake(bridge);
    }

    /// Read one sanitized environment value (for example `HOME`) without
    /// exposing the whole map. Tool homes derive from this, never from PATH.
    pub fn var(&self, name: &str) -> Option<OsString> {
        self.env.get(&OsString::from(name)).cloned()
    }

    /// Translate a host path for local filesystem inspection inside Flatpak.
    /// Executable arguments always retain their original host paths.
    pub fn filesystem_path(&self, path: &Path) -> PathBuf {
        if self.runtime == Runtime::Flatpak
            && ["/usr", "/etc", "/bin", "/sbin", "/lib", "/lib32", "/lib64"]
                .iter()
                .any(|root| path.starts_with(root))
        {
            Path::new("/run/host").join(path.strip_prefix("/").unwrap())
        } else {
            path.to_owned()
        }
    }

    /// Whether `path` is an executable file on the host.
    fn host_file(&self, path: &Path) -> Result<bool, ExecutionError> {
        if self.runtime != Runtime::Flatpak {
            return Ok(
                path.is_file() && rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
            );
        }
        // Validate in the host namespace: sandbox symlinks and runtime files
        // cannot prove that a host executable exists or is runnable.
        for flag in ["-f", "-x"] {
            let command =
                self.flatpak_host_command(Path::new("/usr/bin/test"), &[flag.into(), path.into()])?;
            let result = process::run(command, Limits::default(), &Cancellation::default(), false)?;
            match result.code {
                Some(0) => {}
                Some(1) => return Ok(false),
                _ => return Err(ExecutionError::Failed(result)),
            }
        }
        Ok(true)
    }

    /// Resolve on the host, never by running a shell or probing a packaged runtime.
    pub fn resolve(&self, name: &str) -> Result<Option<PathBuf>, ExecutionError> {
        if name.is_empty() || name.contains('/') {
            return Err(ExecutionError::Invalid(
                "expected an executable name".into(),
            ));
        }
        let path = &self.env[&OsString::from("PATH")];
        if self.runtime == Runtime::Flatpak {
            for dir in std::env::split_paths(path) {
                let candidate = dir.join(name);
                // A cheap mapped filesystem check avoids a host round trip
                // for absent directories; final validation is always remote.
                if fs::symlink_metadata(self.filesystem_path(&candidate)).is_ok()
                    && self.host_file(&candidate)?
                {
                    return Ok(Some(candidate));
                }
            }
            return Ok(None);
        }
        Ok(std::env::split_paths(path).find_map(|dir| {
            let candidate = dir.join(name);
            let target = fs::canonicalize(&candidate).ok()?;
            if self.excluded.iter().any(|root| target.starts_with(root)) {
                return None;
            }
            let metadata = fs::metadata(&target).ok()?;
            (metadata.is_file()
                && rustix::fs::access(&candidate, rustix::fs::Access::EXEC_OK).is_ok())
            .then_some(candidate)
        }))
    }

    pub(crate) fn command(
        &self,
        executable: &Path,
        args: &[OsString],
    ) -> Result<Launch, ExecutionError> {
        if !executable.is_absolute() {
            return Err(ExecutionError::Invalid(
                "host executable must be absolute".into(),
            ));
        }
        if self.runtime == Runtime::Flatpak {
            return self.flatpak_host_command(executable, args);
        }
        let mut command = Command::new(executable);
        command
            .args(args)
            .env_clear()
            .envs(&self.env)
            .current_dir("/");
        Ok(command.into())
    }

    /// Unprivileged bounded execution; arguments are never interpreted by a shell.
    pub fn read(
        &self,
        executable: &Path,
        args: &[OsString],
        limits: Limits,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        process::run(self.command(executable, args)?, limits, cancel, false)
    }

    /// Run a program PkgDeck ships, such as the APT helper. Inside the
    /// Flatpak it runs in the sandbox next to PkgDeck, never on the host,
    /// with only the locale and `env`: host variables don't fit the sandbox.
    pub fn read_bundled(
        &self,
        executable: &Path,
        args: &[OsString],
        env: &[(&str, &str)],
        limits: Limits,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        if self.runtime != Runtime::Flatpak {
            let mut command = self.command(executable, args)?;
            command.envs(env.iter().copied());
            return process::run(command, limits, cancel, false);
        }
        let mut command = Command::new(executable);
        command
            .args(args)
            .env_clear()
            .envs(self.env.iter().filter(|(name, _)| {
                matches!(
                    name.to_str(),
                    Some("LANG" | "LANGUAGE" | "LC_ALL" | "LC_MESSAGES")
                )
            }))
            .envs(env.iter().copied())
            .current_dir("/");
        process::run(command, limits, cancel, false)
    }

    /// The fixed macOS programs app removal runs as the invoking user:
    /// `/bin/ps` to see which apps are open and `/usr/bin/trash` to move an
    /// app the user owns to their Trash. Nothing else runs through here.
    pub fn macos_tool(
        &self,
        executable: &Path,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        self.macos_tool_using(executable, args, cancel, write, process::run)
    }

    fn macos_tool_using(
        &self,
        executable: &Path,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
        run: impl FnOnce(Launch, Limits, &Cancellation, bool) -> Result<Completion, ExecutionError>,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        if !matches!(executable.to_str(), Some("/bin/ps" | "/usr/bin/trash")) {
            return Err(ExecutionError::Invalid(format!(
                "{} is not a macOS tool PkgDeck runs",
                executable.display()
            )));
        }
        run(
            self.command(executable, args)?,
            Limits {
                timeout: std::time::Duration::from_secs(60),
                output_bytes: 4 * 1024 * 1024,
            },
            cancel,
            write,
        )
    }

    /// Add `dir` to PATH, `first` or last, without adding duplicates. A folder
    /// whose name can't join PATH (it has a `:`) is left out.
    fn add_to_path(&mut self, dir: &Path, first: bool) {
        let key = OsString::from("PATH");
        let mut dirs: Vec<PathBuf> = std::env::split_paths(&self.env[&key]).collect();
        if first {
            if dirs.first().is_some_and(|existing| existing == dir) {
                return;
            }
            dirs.retain(|existing| existing != dir);
            dirs.insert(0, dir.to_owned());
        } else {
            if dirs.iter().any(|existing| existing == dir) {
                return;
            }
            dirs.push(dir.to_owned());
        }
        if let Ok(joined) = std::env::join_paths(dirs) {
            self.env.insert(key, joined);
        }
    }

    /// Run an already identified standalone installation as its owner. The
    /// adapter supplies fixed updater arguments, never a user shell command.
    pub(crate) fn standalone_write(
        &self,
        executable: &Path,
        args: &[OsString],
        env: &[(&str, OsString)],
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        // AVM builds solana-verify from source during an Anchor update, which
        // takes minutes on slower machines.
        self.standalone_write_within(
            executable,
            args,
            env,
            std::time::Duration::from_secs(900),
            cancel,
        )
    }

    /// `standalone_write` with a time limit of its own.
    pub(crate) fn standalone_write_within(
        &self,
        executable: &Path,
        args: &[OsString],
        env: &[(&str, OsString)],
        timeout: std::time::Duration,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(true)?;
        let mut host = self.clone();
        // Updaters such as AVM run Cargo themselves, which a desktop app's
        // PATH misses when rustup installed it in the user's home.
        if self.resolve("cargo")?.is_none() {
            if let Some(dir) = self
                .user_install("cargo")?
                .as_deref()
                .and_then(Path::parent)
            {
                host.add_to_path(dir, false);
            }
        }
        host.env.extend(
            env.iter()
                .map(|(key, value)| ((*key).into(), value.clone())),
        );
        let command = host.command(executable, args)?;
        process::run(
            command,
            Limits {
                timeout,
                output_bytes: 1024 * 1024,
            },
            cancel,
            true,
        )
    }

    /// Homebrew always runs as the invoking user, with automatic unrelated work disabled.
    /// Update checks call `brew update` themselves. `HOMEBREW_NO_AUTO_UPDATE` stays
    /// set so `info` and `upgrade` do not fetch on their own.
    pub fn brew(
        &self,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        self.brew_asking(args, cancel, write, true)
    }
    /// [`Self::brew`], with `ask` saying whether a cask's sudo may show the
    /// password dialog. Automatic updates and the CLI pass false: sudo then
    /// runs only under a saved approval, or asks in the CLI's terminal.
    pub fn brew_asking(
        &self,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
        ask: bool,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        let path = self
            .resolve("brew")?
            .ok_or_else(|| ExecutionError::Disabled("Homebrew not found".into()))?;
        let mut host = self.clone();
        for name in [
            "HOMEBREW_NO_AUTO_UPDATE",
            "HOMEBREW_NO_INSTALL_CLEANUP",
            "HOMEBREW_NO_ANALYTICS",
            "HOMEBREW_NO_ENV_HINTS",
            "HOMEBREW_NO_COLOR",
        ] {
            host.env.insert(name.into(), "1".into());
        }
        use_brew_curl_config(
            &mut host.env,
            crate::cache::user_folder(|name| std::env::var_os(name)),
        );
        // The job's cancellation token owns the marker across every native
        // call, including checked casks updated with separate brew calls.
        if ask && write {
            use_askpass(
                &mut host.env,
                std::env::current_exe().ok().as_deref(),
                cancel,
            )?;
        }
        let run = || {
            let command = host.command(&path, args)?;
            process::run(
                command,
                Limits {
                    timeout: std::time::Duration::from_secs(120),
                    output_bytes: 32 * 1024 * 1024,
                },
                cancel,
                write,
            )
        };
        // The installed listings take seconds of Homebrew's own start-up, and
        // their answer only changes with what is installed, fetched cask and
        // formula data, taps, or Homebrew itself.
        let text: Vec<&str> = args.iter().filter_map(|arg| arg.to_str()).collect();
        let source = match text.as_slice() {
            ["info", "--json=v2", "--cask", "--installed"] => Some("homebrew-cask"),
            ["info", "--json=v2", "--installed"] => Some("homebrew"),
            _ => None,
        };
        let result = match source.filter(|_| !write && self.runtime.sees_host_files()) {
            Some(source) => crate::cache::completion(
                crate::cache::Store::user().as_ref(),
                source,
                "brew",
                &text,
                &self.brew_watches(&path, self.brew_cache_folder().as_deref()),
                &[],
                run,
            )?,
            None => run()?,
        };
        result.require_zero()
    }

    /// Where Homebrew answers may be kept between runs, and everything they
    /// depend on. `None` in a sandbox, without a cache, or without Homebrew.
    /// Homebrew says where its data is, since `brew.env` files can move it.
    pub fn brew_cache(&self) -> Option<(crate::cache::Store, Vec<crate::cache::Watch>)> {
        if !self.runtime.sees_host_files() {
            return None;
        }
        let brew = self.resolve("brew").ok().flatten()?;
        let asked = self
            .brew_asking(&["--cache".into()], &Cancellation::default(), false, false)
            .ok()?;
        let cache = PathBuf::from(String::from_utf8_lossy(&asked.stdout).trim());
        Some((
            crate::cache::Store::user()?,
            self.brew_details_watches(&brew, &cache)?,
        ))
    }

    /// Everything Homebrew package details depend on, with `cache` being
    /// Homebrew's cache folder. `None` when its fetched data isn't there, so
    /// a wrong folder turns keeping off instead of keeping stale details.
    pub(crate) fn brew_details_watches(
        &self,
        brew: &Path,
        cache: &Path,
    ) -> Option<Vec<crate::cache::Watch>> {
        if !cache.is_absolute() || !cache.join("api").is_dir() {
            return None;
        }
        Some(self.brew_watches(brew, Some(cache))).filter(|watches| !watches.is_empty())
    }

    /// Returns `name` from the sanitized host environment when it is an absolute path.
    pub(crate) fn abs_var(&self, name: &str) -> Option<PathBuf> {
        self.var(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    }

    fn with_env<'a>(&'a self, extra: &[(&str, OsString)]) -> std::borrow::Cow<'a, Self> {
        let mut host = std::borrow::Cow::Borrowed(self);
        if !extra.is_empty() {
            let owned = host.to_mut();
            for (name, value) in extra {
                owned.env.insert((*name).into(), value.clone());
            }
        }
        host
    }

    /// Homebrew's cache folder as its default or `HOMEBREW_CACHE` puts it.
    fn brew_cache_folder(&self) -> Option<PathBuf> {
        self.abs_var("HOMEBREW_CACHE").or_else(|| {
            let home = self.var("HOME").map(PathBuf::from)?;
            Some(if cfg!(target_os = "macos") {
                home.join("Library/Caches/Homebrew")
            } else {
                self.var("XDG_CACHE_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join(".cache"))
                    .join("Homebrew")
            })
        })
    }

    /// Everything a Homebrew installed-package listing depends on, with
    /// `cache` being Homebrew's cache folder.
    pub(crate) fn brew_watches(
        &self,
        brew: &Path,
        cache: Option<&Path>,
    ) -> Vec<crate::cache::Watch> {
        use crate::cache::Watch;
        let brew = fs::canonicalize(brew).unwrap_or_else(|_| brew.to_owned());
        // bin/brew lives in the Homebrew repository, which is the prefix on
        // Apple Silicon and a Homebrew folder inside it elsewhere.
        let Some(repository) = brew.parent().and_then(Path::parent).map(Path::to_owned) else {
            return vec![];
        };
        let prefix = if repository
            .file_name()
            .is_some_and(|name| name == "Homebrew")
        {
            repository
                .parent()
                .map_or_else(|| repository.clone(), Path::to_owned)
        } else {
            repository.clone()
        };
        let mut watches = vec![
            Watch::tree(prefix.join("Caskroom"), 2),
            Watch::tree(prefix.join("Cellar"), 2),
            // Which installed version is linked.
            Watch::tree(prefix.join("var/homebrew/linked"), 1),
            Watch::tree(repository.join("Library/Taps"), 4),
            Watch::file(repository.join(".git/HEAD")),
        ];
        watches.extend(cache.map(|cache| Watch::tree(cache.join("api"), 2)));
        watches
    }

    /// Official installers put Cargo, rustup, Nix, pixi and the conda family outside
    /// the PATH a desktop app starts with, and Node version managers put npm and
    /// pnpm there only in a shell they set up. Only their fixed per-user locations,
    /// or the executable a `conda init` shell names, are tried.
    fn user_install(&self, name: &str) -> Result<Option<PathBuf>, ExecutionError> {
        let path = |key: &str| self.abs_var(key);
        let home = path("HOME");
        let mut candidates = vec![];
        match name {
            "pixi" => {
                candidates.extend(path("PIXI_HOME").map(|dir| dir.join("bin/pixi")));
                candidates.extend(home.as_ref().map(|home| home.join(".pixi/bin/pixi")));
            }
            "conda" | "mamba" => {
                candidates.extend(path("CONDA_EXE").map(|exe| exe.with_file_name(name)));
                for dir in ["miniforge3", "miniconda3", "anaconda3", "mambaforge"] {
                    candidates.extend(
                        home.as_ref()
                            .map(|home| home.join(dir).join("bin").join(name)),
                    );
                }
            }
            // `go install` writes to GOBIN, else GOPATH/bin, else ~/go/bin.
            "go" => {
                candidates.extend(path("GOROOT").map(|dir| dir.join("bin/go")));
                candidates.push("/usr/local/go/bin/go".into());
                candidates.push("/opt/homebrew/bin/go".into());
            }
            "dotnet" => {
                candidates.extend(path("DOTNET_ROOT").map(|dir| dir.join("dotnet")));
                candidates.extend(home.as_ref().map(|home| home.join(".dotnet/dotnet")));
                candidates.push("/usr/local/share/dotnet/dotnet".into());
            }
            // rustup puts cargo and its own binary in the same folder.
            "cargo" | "rustup" => {
                candidates.extend(path("CARGO_HOME").map(|dir| dir.join("bin").join(name)));
                candidates.extend(home.as_ref().map(|home| home.join(".cargo/bin").join(name)));
            }
            // Single-user installs link into the profile; multi-user ones
            // into the default profile.
            "nix" => {
                candidates.extend(home.as_ref().map(|home| home.join(".nix-profile/bin/nix")));
                candidates.push("/nix/var/nix/profiles/default/bin/nix".into());
            }
            "micromamba" => {
                candidates.extend(path("MAMBA_EXE"));
                candidates.extend(home.as_ref().map(|home| home.join(".local/bin/micromamba")));
            }
            "bun" => {
                candidates.extend(path("BUN_INSTALL").map(|dir| dir.join("bin/bun")));
                candidates.extend(home.as_ref().map(|home| home.join(".bun/bin/bun")));
            }
            "uv" | "pipx" | "mise" => {
                candidates.extend(home.as_ref().map(|home| home.join(".local/bin").join(name)));
                candidates.extend(path("HOMEBREW_PREFIX").map(|dir| dir.join("bin").join(name)));
            }
            // The default Node of fnm, Volta, nvm, mise, asdf and nodenv, plus
            // standalone pnpm and HOMEBREW_PREFIX locations desktop PATH often misses.
            "node" | "npm" | "pnpm" => {
                let data = path("XDG_DATA_HOME")
                    .or_else(|| home.as_ref().map(|home| home.join(".local/share")));
                let fnm = [
                    path("FNM_DIR"),
                    data.as_ref().map(|data| data.join("fnm")),
                    home.as_ref().map(|home| home.join(".fnm")),
                    home.as_ref()
                        .map(|home| home.join("Library/Application Support/fnm")),
                ];
                for dir in fnm.into_iter().flatten() {
                    candidates.push(dir.join("aliases/default/bin").join(name));
                }
                candidates.extend(
                    path("VOLTA_HOME")
                        .or_else(|| home.as_ref().map(|home| home.join(".volta")))
                        .map(|dir| dir.join("bin").join(name)),
                );
                let nvm = path("NVM_DIR").or_else(|| home.as_ref().map(|home| home.join(".nvm")));
                candidates.extend(
                    nvm.and_then(|nvm| self.nvm_default(&nvm))
                        .map(|dir| dir.join("bin").join(name)),
                );
                candidates.extend(
                    path("MISE_DATA_DIR")
                        .or_else(|| data.as_ref().map(|data| data.join("mise")))
                        .map(|dir| dir.join("shims").join(name)),
                );
                candidates.extend(
                    path("ASDF_DATA_DIR")
                        .or_else(|| home.as_ref().map(|home| home.join(".asdf")))
                        .map(|dir| dir.join("shims").join(name)),
                );
                candidates.extend(
                    path("NODENV_ROOT")
                        .or_else(|| home.as_ref().map(|home| home.join(".nodenv")))
                        .map(|dir| dir.join("shims").join(name)),
                );
                if name == "pnpm" {
                    candidates.extend(
                        self.pnpm_home_candidates()
                            .into_iter()
                            .map(|dir| dir.join("pnpm")),
                    );
                }
                candidates.extend(path("HOMEBREW_PREFIX").map(|dir| dir.join("bin").join(name)));
            }
            _ => {}
        }
        for candidate in candidates {
            if candidate.file_name().is_some_and(|file| file == name)
                && self.host_file(&candidate)?
            {
                return Ok(Some(candidate));
            }
        }
        Ok(None)
    }

    /// Standard pnpm global bin locations in priority order (`PNPM_HOME` first,
    /// then XDG/Linux and macOS defaults).
    fn pnpm_home_candidates(&self) -> Vec<PathBuf> {
        let home = self.abs_var("HOME");
        let data = self
            .abs_var("XDG_DATA_HOME")
            .or_else(|| home.as_ref().map(|home| home.join(".local/share")));
        [
            self.abs_var("PNPM_HOME"),
            data.map(|data| data.join("pnpm")),
            home.map(|home| home.join("Library/pnpm")),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Where `name` runs from: the PATH, or else a per-user install a
    /// desktop app's PATH misses (see [`Self::user_install`]).
    pub fn find(&self, name: &str) -> Result<Option<PathBuf>, ExecutionError> {
        match self.resolve(name)? {
            Some(path) => Ok(Some(path)),
            None => self.user_install(name),
        }
    }

    /// The Node nvm's `default` alias names: an exact version, or the newest
    /// installed one it starts with (`22`, `22.1`). Other aliases, such as
    /// `lts/*` or `node`, or a missing `default` alias, get the newest
    /// installed version.
    fn nvm_default(&self, nvm: &Path) -> Option<PathBuf> {
        let versions = nvm.join("versions/node");
        let numbers = |name: &str| -> Option<Vec<u64>> {
            name.strip_prefix('v')?
                .split('.')
                .map(|part| part.parse().ok())
                .collect()
        };
        let wanted: Option<Vec<u64>> =
            fs::read_to_string(self.filesystem_path(&nvm.join("alias/default")))
                .ok()
                .and_then(|alias| {
                    let alias = alias.trim().trim_start_matches('v');
                    alias.split('.').map(|part| part.parse().ok()).collect()
                });
        fs::read_dir(self.filesystem_path(&versions))
            .ok()?
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter_map(|name| Some((numbers(&name)?, name)))
            .filter(|(version, _)| {
                wanted
                    .as_ref()
                    .is_none_or(|wanted| version.starts_with(wanted))
            })
            .max()
            .map(|(_, name)| versions.join(name))
    }

    /// Development tools always run as the invoking user with a bounded
    /// output cap; arguments are never interpreted by a shell. `label` names
    /// the manager for disabled diagnostics.
    pub fn dev_tool(
        &self,
        executable: &str,
        label: &str,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        self.dev_tool_with(executable, label, args, &[], cancel, write)
    }
    /// [`dev_tool`](Self::dev_tool) with extra variables set for this one run.
    pub fn dev_tool_with(
        &self,
        executable: &str,
        label: &str,
        args: &[OsString],
        env: &[(&str, OsString)],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        let mut host = self.with_env(env);
        let path = match self.resolve(executable)? {
            Some(path) => path,
            None => {
                let path = self
                    .user_install(executable)?
                    .ok_or_else(|| ExecutionError::Disabled(format!("{label} not found")))?;
                // npm and pnpm start the `node` next to them, through PATH.
                // An install is found by its file name, so it has a folder.
                let dir = path.parent().expect("a found install has a folder");
                host.to_mut().add_to_path(dir, true);
                path
            }
        };
        // npm and pnpm scripts invoke `#!/usr/bin/env node` through PATH. When
        // pnpm/npm lives on PATH (or in PNPM_HOME) while Node lives in a
        // version manager (fnm, nvm, Volta, mise, asdf, nodenv), ensure `node`
        // is reachable on PATH too.
        if matches!(executable, "npm" | "pnpm") && host.resolve("node")?.is_none() {
            if let Some(node) = host.user_install("node")? {
                let dir = node.parent().expect("a found install has a folder");
                host.to_mut().add_to_path(dir, false);
            }
        }
        // pnpm 11+ refuses global commands when its configured global bin
        // directory exists on disk but is missing from a desktop app's PATH.
        if executable == "pnpm" {
            if let Some(dir) = host
                .pnpm_home_candidates()
                .into_iter()
                .find(|dir| self.filesystem_path(dir).is_dir())
            {
                host.to_mut().add_to_path(&dir, false);
            }
        }
        let command = host.command(&path, args)?;
        let result = process::run(
            command,
            Limits {
                timeout: std::time::Duration::from_secs(300),
                output_bytes: 32 * 1024 * 1024,
            },
            cancel,
            write,
        )?;
        result.require_zero()
    }

    /// True when the `docker` executable is emulated by Podman (the
    /// `/usr/bin/docker` wrapper script or a symlink to `podman`). The Docker
    /// backend stays unregistered on such hosts so Podman remains the single
    /// source of truth for the shared image store.
    pub fn docker_is_podman_shim(&self) -> bool {
        let path = match self.resolve("docker").ok().flatten() {
            Some(path) => path,
            None => return false,
        };
        let probe = self.filesystem_path(&path);
        // Symlink directly to the podman binary.
        if fs::read_link(&probe)
            .ok()
            .is_some_and(|target| target.file_name().is_some_and(|name| name == "podman"))
        {
            return true;
        }
        // A path can have different names on disk. The device and inode
        // identify hard links and symlink chains that lead to the same file.
        // Only compare them when both programs are in this filesystem view.
        use std::os::unix::fs::MetadataExt;
        let identity = |path: &Path| {
            fs::metadata(path)
                .ok()
                .map(|metadata| (metadata.dev(), metadata.ino()))
        };
        if self.runtime != Runtime::Flatpak
            && self.resolve("podman").ok().flatten().is_some_and(|podman| {
                identity(&podman).is_some_and(|id| identity(&path) == Some(id))
            })
        {
            return true;
        }
        // Wrapper script that execs podman; ELF binaries are never parsed.
        let script = fs::metadata(&probe)
            .ok()
            .filter(|meta| meta.len() < 65536)
            .and_then(|_| fs::read(&probe).ok());
        script.is_some_and(|bytes| {
            let text = String::from_utf8_lossy(&bytes);
            text.starts_with("#!")
                && text.lines().any(|line| {
                    let line = line.trim();
                    line.starts_with("exec ")
                        && line
                            .split_whitespace()
                            .any(|word| word.trim_matches('"').rsplit('/').next() == Some("podman"))
                })
        })
    }

    /// Run Docker or Podman as the invoking user. Reads use a short deadline so
    /// a stopped daemon cannot stall every package view; pulls and removals keep
    /// the normal deferred-cancellation write contract.
    pub fn container_engine(
        &self,
        executable: &str,
        label: &str,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        let path = self
            .resolve(executable)?
            .ok_or_else(|| ExecutionError::Disabled(format!("{label} not found")))?;
        let command = self.command(&path, args)?;
        let result = process::run(
            command,
            Limits {
                timeout: if write {
                    std::time::Duration::from_secs(300)
                } else {
                    std::time::Duration::from_secs(8)
                },
                output_bytes: 32 * 1024 * 1024,
            },
            cancel,
            write,
        )?;
        result.require_zero()
    }

    /// pip inside an explicitly selected virtual environment. `venv` must be
    /// the environment root; `<venv>/bin/python -m pip` is the only entry
    /// point so system pip is never touched. User-scoped like `dev_tool`.
    /// The interpreter symlink is deliberately never resolved: venv discovery
    /// uses `argv[0]`'s directory, and resolving it would escape into the
    /// base interpreter's site packages. A `pyvenv.cfg` marker is required.
    pub fn venv_pip(
        &self,
        venv: &Path,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        self.venv_pip_with(venv, args, &[], cancel, write)
    }
    /// [`venv_pip`](Self::venv_pip) with extra variables set for this one run.
    pub fn venv_pip_with(
        &self,
        venv: &Path,
        args: &[OsString],
        env: &[(&str, OsString)],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        if !venv.is_absolute() {
            return Err(ExecutionError::Invalid(
                "virtual environment path must be absolute".into(),
            ));
        }
        let missing = || ExecutionError::Disabled("pip virtual environment not found".into());
        let python = venv.join("bin/python");
        let meta = fs::symlink_metadata(self.filesystem_path(&python)).map_err(|_| missing())?;
        if !meta.file_type().is_symlink() && !meta.is_file() {
            return Err(missing());
        }
        if !fs::metadata(self.filesystem_path(&venv.join("pyvenv.cfg")))
            .is_ok_and(|marker| marker.is_file())
        {
            return Err(missing());
        }
        // Where the python really is. The excluded roots are real paths too,
        // so a bundle is found under any name, also when it holds no more
        // than the environment's bin folder. The names count as well: a
        // root that was not there to resolve stays as it was named.
        let real_python =
            fs::canonicalize(self.filesystem_path(venv)).map(|real| real.join("bin/python"));
        if self.excluded.iter().any(|root| {
            real_python
                .as_ref()
                .is_ok_and(|real| real.starts_with(root))
                || venv.starts_with(root)
                || python.starts_with(root)
        }) {
            return Err(missing());
        }
        if !self.host_file(&python)? {
            return Err(missing());
        }
        let mut full = vec![OsString::from("-m"), OsString::from("pip")];
        full.extend(args.iter().cloned());
        let host = self.with_env(env);
        let command = host.command(&python, &full)?;
        let result = process::run(
            command,
            Limits {
                timeout: std::time::Duration::from_secs(300),
                output_bytes: 32 * 1024 * 1024,
            },
            cancel,
            write,
        )?;
        result.require_zero()
    }

    /// APT-only authorization boundary.
    /// User-scoped tools never enter this path, and the frontend itself must not be root.
    pub fn apt(
        &self,
        action: AptAction,
        authorization: Authorization,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(true)?;
        let result = self.privileged(
            Path::new("/usr/bin/apt-get"),
            &action.arguments()?,
            authorization,
            cancel,
        )?;
        classify_apt(result)
    }

    /// Execute one validated APT transaction with several exact targets.
    pub fn apt_group(
        &self,
        actions: &[AptAction],
        authorization: Authorization,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        // A request that makes no sense is refused first, as root too.
        let arguments = AptAction::group_arguments(actions)?;
        refuse_root(true)?;
        classify_apt(self.privileged(
            Path::new("/usr/bin/apt-get"),
            &arguments,
            authorization,
            cancel,
        )?)
    }

    /// Runs Flatpak from the invoking user's sanitized environment. System writes
    /// use the same non-interactive authorization boundary as APT.
    pub fn flatpak(
        &self,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
        system: bool,
        authorization: Authorization,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        let path = if write && system {
            if self.runtime == Runtime::Flatpak {
                let path = Path::new("/usr/bin/flatpak");
                if !self.host_file(path)? {
                    return Err(ExecutionError::Disabled("system Flatpak not found".into()));
                }
                path.to_owned()
            } else {
                system_flatpak_path(Path::new("/usr/bin/flatpak"))?
            }
        } else {
            self.resolve("flatpak")?
                .ok_or_else(|| ExecutionError::Disabled("Flatpak not found".into()))?
        };
        if write && system {
            return self.privileged(&path, args, authorization, cancel);
        }
        let command = self.command(&path, args)?;
        let result = process::run(command, FLATPAK_QUERY_LIMITS, cancel, write)?;
        result.require_zero()
    }
}

// Remote catalog queries can download metadata on their first call. Keep
// them cancellable, but allow more time and output than local reads.
const FLATPAK_QUERY_LIMITS: Limits = Limits {
    timeout: std::time::Duration::from_secs(120),
    output_bytes: 32 * 1024 * 1024,
};

impl Host {
    pub fn system_flatpak_available(&self) -> bool {
        cfg!(target_os = "linux")
            && self
                .host_file(Path::new("/usr/bin/flatpak"))
                .unwrap_or(false)
    }

    /// `executable` on the host, from `/` with only the sanitized
    /// environment, through the Flatpak portal.
    fn flatpak_host_command(
        &self,
        executable: &Path,
        #[cfg_attr(not(target_os = "linux"), allow(unused_variables))] args: &[OsString],
    ) -> Result<Launch, ExecutionError> {
        if !executable.is_absolute() {
            return Err(ExecutionError::Invalid(
                "host executable must be absolute".into(),
            ));
        }
        #[cfg(target_os = "linux")]
        {
            let argv = std::iter::once(executable.as_os_str().to_owned())
                .chain(args.iter().cloned())
                .collect();
            if let Some(program) = self.portal.program(argv, Some(self.env.clone())) {
                return Ok(Launch::host(program));
            }
        }
        Err(ExecutionError::Disabled(
            "Flatpak host bridge is unavailable".into(),
        ))
    }

    fn source_editor_path(
        &self,
        authorization: Authorization,
    ) -> Result<Option<PathBuf>, ExecutionError> {
        let env = Path::new("/usr/bin/env");
        let (authenticator, _) = authorization.prefix(env);
        self.source_editor_path_with(
            Path::new(authenticator),
            env,
            &[
                Path::new("/usr/bin/software-properties-qt"),
                Path::new("/usr/bin/software-properties-gtk"),
            ],
        )
    }

    fn source_editor_path_with(
        &self,
        authenticator: &Path,
        env: &Path,
        editors: &[&Path],
    ) -> Result<Option<PathBuf>, ExecutionError> {
        if !cfg!(target_os = "linux")
            || self.resolve("apt-get")?.is_none()
            || !self.host_file(authenticator)?
            || !self.host_file(env)?
            || self.var("DISPLAY").is_none()
        {
            return Ok(None);
        }
        for path in editors {
            if self.host_file(path)? {
                return Ok(Some((*path).to_owned()));
            }
        }
        Ok(None)
    }

    pub fn source_editor_available(&self, authorization: Authorization) -> bool {
        self.source_editor_path(authorization)
            .ok()
            .flatten()
            .is_some()
    }

    fn source_editor_command(
        &self,
        authorization: Authorization,
        editor: &Path,
    ) -> Result<Launch, ExecutionError> {
        let (authenticator, mut args) = authorization.prefix(Path::new("/usr/bin/env"));
        for name in ["DISPLAY", "XAUTHORITY"] {
            if let Some(value) = self.var(name) {
                let mut assignment = OsString::from(format!("{name}="));
                assignment.push(value);
                args.push(assignment);
            }
        }
        args.push(editor.as_os_str().to_owned());
        self.command(Path::new(authenticator), &args)
    }

    fn run_source_editor(command: impl Into<Launch>) -> Result<(), ExecutionError> {
        let status = command
            .into()
            .status()
            .map_err(|error| ExecutionError::Io(error.to_string()))?;
        if status.success() {
            Ok(())
        } else {
            Err(ExecutionError::Io(format!(
                "Software Sources exited with {status}"
            )))
        }
    }

    /// Run the distro editor with the authentication its desktop entry expects.
    pub fn open_source_editor(&self, authorization: Authorization) -> Result<(), ExecutionError> {
        let path = self.source_editor_path(authorization)?.ok_or_else(|| {
            ExecutionError::Disabled("APT Software Sources editor is unavailable".into())
        })?;
        Self::run_source_editor(self.source_editor_command(authorization, &path)?)
    }

    /// Install one reviewed repository definition under a content-addressed
    /// filename. The caller validates both bytes and kind before this boundary.
    pub(crate) fn install_repository_file(
        &self,
        source: &Path,
        backend: &str,
        suffix: &str,
        digest: &str,
        authorization: Authorization,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        self.install_repository_file_with(source, backend, suffix, digest, |args| {
            self.privileged(Path::new("/usr/bin/install"), args, authorization, cancel)
        })
    }

    fn install_repository_file_with(
        &self,
        source: &Path,
        backend: &str,
        suffix: &str,
        digest: &str,
        execute: impl FnOnce(&[OsString]) -> Result<Completion, ExecutionError>,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(true)?;
        let args = repository_install_args(source, backend, suffix, digest)?;
        execute(&args)
    }

    /// The distro's One Click installer owns its own preview and authorization.
    pub(crate) fn one_click(
        &self,
        source: &Path,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        self.one_click_with_candidates(
            source,
            cancel,
            &[
                Path::new("/usr/sbin/OneClickInstallUI"),
                Path::new("/usr/bin/OneClickInstallUI"),
            ],
        )
    }

    fn one_click_with_candidates(
        &self,
        source: &Path,
        cancel: &Cancellation,
        candidates: &[&Path],
    ) -> Result<Completion, ExecutionError> {
        let executable = candidates
            .iter()
            .map(|path| path.to_path_buf())
            .find(|path| self.host_file(path).unwrap_or(false))
            .ok_or_else(|| {
                ExecutionError::Disabled("openSUSE One Click installer is unavailable".into())
            })?;
        process::run(
            self.command(&executable, &[source.as_os_str().to_os_string()])?,
            Limits::default(),
            cancel,
            true,
        )
    }

    /// Runs a distro package manager. Writes always use a fixed system path before
    /// entering the authorization boundary, never an executable found in PATH.
    pub fn system_manager(
        &self,
        executable: &str,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
        authorization: Authorization,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        let path = if write {
            // Privileged writes only ever run the manager from its fixed
            // system location, never whatever PATH finds first.
            let dirs: &[&str] = match executable {
                "apk" => &["/sbin", "/usr/sbin"],
                "port" => &["/opt/local/bin"],
                "softwareupdate" => &["/usr/sbin"],
                // Moves a system-owned app to the Trash (see mac_apps.rs).
                "mv" => &["/bin"],
                _ => &["/usr/bin"],
            };
            let mut found = None;
            for dir in dirs {
                let path = Path::new(dir).join(executable);
                if self.host_file(&path)? {
                    found = Some(path);
                    break;
                }
            }
            found.ok_or_else(|| ExecutionError::Disabled(format!("{executable} not found")))?
        } else {
            match self.resolve(executable)? {
                Some(path) => path,
                // MacPorts' folder is rarely on a shell's PATH.
                None if executable == "port"
                    && self.host_file(Path::new("/opt/local/bin/port"))? =>
                {
                    PathBuf::from("/opt/local/bin/port")
                }
                None if executable == "softwareupdate"
                    && self.host_file(Path::new("/usr/sbin/softwareupdate"))? =>
                {
                    PathBuf::from("/usr/sbin/softwareupdate")
                }
                None => return Err(ExecutionError::Disabled(format!("{executable} not found"))),
            }
        };
        if write {
            self.privileged(&path, args, authorization, cancel)
        } else {
            let timeout = read_timeout(executable, args);
            let command = self.command(&path, args)?;
            let result = process::run(
                command,
                Limits {
                    timeout,
                    output_bytes: Limits::default().output_bytes,
                },
                cancel,
                false,
            )?;
            result.require_zero()
        }
    }

    /// Refresh an index the user owns, such as DNF's user cache or one of
    /// PkgDeck's own copies (see `private_index`). The first one downloads
    /// every index, which can take minutes.
    pub fn refresh_index(
        &self,
        executable: &str,
        args: &[OsString],
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        let path = self
            .resolve(executable)?
            .ok_or_else(|| ExecutionError::Disabled(format!("{executable} not found")))?;
        let result = process::run(
            self.command(&path, args)?,
            Limits {
                timeout: std::time::Duration::from_secs(600),
                output_bytes: 32 * 1024 * 1024,
            },
            cancel,
            false,
        )?;
        result.require_zero()
    }

    fn privileged(
        &self,
        executable: &Path,
        args: &[OsString],
        authorization: Authorization,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        if let Some(result) = crate::batch::run_in_scope(executable, args, cancel) {
            return result;
        }
        #[cfg(target_os = "macos")]
        if asks_macos_administrator(self.runtime, authorization) {
            return self.macos_administrator(executable, args, cancel);
        }
        let (program, mut prefixed) = authorization.prefix(executable);
        prefixed.extend(args.iter().cloned());
        let mut host = self.clone();
        host.env.insert("PATH".into(), SYSTEM_PATH.into());
        let command = host.command(Path::new(program), &prefixed)?;
        administrator_access(
            process::run(command, Limits::default(), cancel, true)?,
            authorization,
        )
    }
}

#[cfg(target_os = "macos")]
impl Host {
    /// Run one command as root after macOS's own administrator password
    /// dialog. Every argument is shell-quoted and then escaped for AppleScript,
    /// so no argument can change the command.
    fn macos_administrator(
        &self,
        executable: &Path,
        args: &[OsString],
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        let script = administrator_script(executable, args)?;
        let mut host = self.clone();
        host.env.insert("PATH".into(), SYSTEM_PATH.into());
        let osascript = Path::new("/usr/bin/osascript");
        let command = host.command(osascript, &["-e".into(), script.into()])?;
        administrator_result(process::run(command, Limits::default(), cancel, true)?)
    }
}

/// macOS has no polkit; its system prompt is the administrator password
/// dialog. Only a polkit request from PkgDeck running as a plain Mac app
/// goes to it.
#[cfg(any(target_os = "macos", test))]
fn asks_macos_administrator(runtime: Runtime, authorization: Authorization) -> bool {
    runtime == Runtime::Native && matches!(authorization, Authorization::Polkit)
}

/// AppleScript error -128 is the password dialog's Cancel button.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn administrator_result(result: Completion) -> Result<Completion, ExecutionError> {
    if result.code != Some(0) && String::from_utf8_lossy(&result.stderr).contains("(-128)") {
        return Err(ExecutionError::AuthorizationCancelled);
    }
    Ok(result)
}

/// One shell command line with every word single-quoted.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn shell_command(
    executable: &Path,
    args: &[OsString],
) -> Result<String, ExecutionError> {
    let quote = |arg: &std::ffi::OsStr| -> Result<String, ExecutionError> {
        let text = arg
            .to_str()
            .filter(|text| !text.contains('\0'))
            .ok_or_else(|| {
                ExecutionError::Invalid("administrator command arguments must be text".into())
            })?;
        Ok(format!("'{}'", text.replace('\'', "'\\''")))
    };
    Ok(std::iter::once(executable.as_os_str())
        .chain(args.iter().map(OsString::as_os_str))
        .map(quote)
        .collect::<Result<Vec<_>, _>>()?
        .join(" "))
}

/// An AppleScript string literal.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn applescript_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// `do shell script "'/opt/local/bin/port' '-N' 'install' 'xz'" …`
#[cfg(any(target_os = "macos", test))]
pub(crate) fn administrator_script(
    executable: &Path,
    args: &[OsString],
) -> Result<String, ExecutionError> {
    Ok(format!(
        "do shell script {} with administrator privileges without altering line endings",
        applescript_string(&shell_command(executable, args)?)
    ))
}

fn flatpak_host_environment() -> Option<BTreeMap<OsString, OsString>> {
    #[cfg(target_os = "linux")]
    return flatpak_host_environment_from(&crate::portal::Portal::session());
    #[cfg(not(target_os = "linux"))]
    None
}

fn system_flatpak_path(path: &Path) -> Result<PathBuf, ExecutionError> {
    if !path.is_file() {
        return Err(ExecutionError::Disabled("system Flatpak not found".into()));
    }
    Ok(path.to_owned())
}

/// The environment the host's Flatpak session helper has, which is the
/// user's session environment.
#[cfg(target_os = "linux")]
fn flatpak_host_environment_from(
    portal: &crate::portal::Portal,
) -> Option<BTreeMap<OsString, OsString>> {
    let program = portal.program(vec!["/usr/bin/env".into(), "-0".into()], None)?;
    let output = process::run(
        Launch::host(program),
        Limits::default(),
        &Cancellation::default(),
        false,
    )
    .ok()?;
    if output.code != Some(0) || output.truncated {
        return None;
    }
    parse_flatpak_host_environment(&output.stdout)
}

#[cfg(target_os = "linux")]
fn parse_flatpak_host_environment(output: &[u8]) -> Option<BTreeMap<OsString, OsString>> {
    let mut env = BTreeMap::new();
    for entry in output.split(|byte| *byte == 0) {
        if entry.is_empty() {
            continue;
        }
        let split = entry.iter().position(|byte| *byte == b'=')?;
        use std::os::unix::ffi::OsStringExt;
        env.insert(
            OsString::from_vec(entry[..split].to_vec()),
            OsString::from_vec(entry[split + 1..].to_vec()),
        );
    }
    Some(env)
}

#[derive(Clone, Copy, Debug)]
pub enum Authorization {
    /// Uses an existing desktop polkit agent; never reads passwords from application pipes.
    Polkit,
    /// Requires an existing sudo grant; never prompts or changes sudo policy.
    SudoNonInteractive,
}

impl Authorization {
    pub(crate) fn prefix(self, executable: &Path) -> (&'static str, Vec<OsString>) {
        match self {
            Self::Polkit => (
                "/usr/bin/pkexec",
                vec!["--disable-internal-agent".into(), executable.into()],
            ),
            Self::SudoNonInteractive => (
                "/usr/bin/sudo",
                vec!["-n".into(), "--".into(), executable.into()],
            ),
        }
    }
}

#[derive(Clone, Debug)]
pub enum AptAction {
    Refresh,
    Upgrade(String),
    UpgradeAll,
    Install(String),
    InstallLocal(PathBuf),
    Remove(String),
    Autoremove,
    Clean,
}

impl AptAction {
    pub fn group_arguments(actions: &[Self]) -> Result<Vec<OsString>, ExecutionError> {
        let Some(first) = actions.first() else {
            return Err(ExecutionError::Invalid("empty APT transaction".into()));
        };
        let kind = std::mem::discriminant(first);
        if !matches!(first, Self::Install(_) | Self::Remove(_) | Self::Upgrade(_))
            || actions
                .iter()
                .any(|action| std::mem::discriminant(action) != kind)
        {
            return Err(ExecutionError::Invalid(
                "mixed APT transaction verbs".into(),
            ));
        }
        let mut arguments = first.arguments()?;
        for action in &actions[1..] {
            let next = action.arguments()?;
            arguments.push(next.last().expect("validated target").clone());
        }
        Ok(arguments)
    }
    pub fn arguments(&self) -> Result<Vec<OsString>, ExecutionError> {
        let (operation, package) = match self {
            Self::Refresh => {
                return Ok([
                    "--assume-yes",
                    "-o",
                    "DPkg::Lock::Timeout=0",
                    "-o",
                    "APT::Update::Error-Mode=any",
                    "update",
                ]
                .map(OsString::from)
                .to_vec());
            }
            Self::UpgradeAll => {
                return Ok([
                    "--assume-yes",
                    "-o",
                    "DPkg::Lock::Timeout=0",
                    "-o",
                    "APT::Get::allow-downgrades=false",
                    "-o",
                    "APT::Get::Force-Yes=false",
                    "dist-upgrade",
                ]
                .map(OsString::from)
                .to_vec());
            }
            Self::Autoremove => {
                return Ok([
                    "--assume-yes",
                    "-o",
                    "DPkg::Lock::Timeout=0",
                    "--purge",
                    "autoremove",
                ]
                .map(OsString::from)
                .to_vec());
            }
            Self::Clean => {
                return Ok(["--assume-yes", "-o", "DPkg::Lock::Timeout=0", "clean"]
                    .map(OsString::from)
                    .to_vec());
            }
            Self::InstallLocal(path) => {
                if !path.is_absolute() || path.extension().is_none_or(|ext| ext != "deb") {
                    return Err(ExecutionError::Invalid(
                        "expected an absolute .deb path".into(),
                    ));
                }
                return Ok(vec![
                    "--assume-yes".into(),
                    "-o".into(),
                    "DPkg::Lock::Timeout=0".into(),
                    "--no-remove".into(),
                    "--".into(),
                    "install".into(),
                    path.as_os_str().to_os_string(),
                ]);
            }
            Self::Upgrade(package) => ("install", package),
            Self::Install(package) => ("install", package),
            Self::Remove(package) => ("remove", package),
        };
        let name = package
            .split_once(':')
            .map_or(package.as_str(), |(name, _)| name);
        let arch_valid = package.split_once(':').is_none_or(|(_, arch)| {
            !arch.is_empty()
                && arch
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
        if !arch_valid
            || name.len() < 2
            || !name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"+.-".contains(&b))
        {
            return Err(ExecutionError::Invalid(
                "expected a Debian package name, not a path or option".into(),
            ));
        }
        let mut args = vec!["--assume-yes", "-o", "DPkg::Lock::Timeout=0"];
        if operation == "install" {
            args.push("--no-remove");
        }
        if matches!(self, Self::Upgrade(_)) {
            args.extend([
                "-o",
                "APT::Get::allow-downgrades=false",
                "-o",
                "APT::Get::Force-Yes=false",
                "--only-upgrade",
            ]);
        }
        args.extend(["--", operation, package]);
        Ok(args.into_iter().map(OsString::from).collect())
    }
}

/// Whether a privileged program got to run at all. pkexec exits with 126 for
/// a dismissed dialog and 127 when it's not authorized, which is also what
/// KDE's agent gives for a closed dialog. `sudo -n` exits with 1 and says so.
fn administrator_access(
    result: Completion,
    authorization: Authorization,
) -> Result<Completion, ExecutionError> {
    match (authorization, result.code) {
        (Authorization::Polkit, Some(126)) => Err(ExecutionError::AuthorizationCancelled),
        (Authorization::Polkit, Some(127)) => Err(ExecutionError::AuthorizationDenied),
        (Authorization::SudoNonInteractive, Some(1))
            if String::from_utf8_lossy(&result.stderr).contains("sudo:") =>
        {
            Err(ExecutionError::AuthorizationDenied)
        }
        _ => Ok(result),
    }
}

pub fn classify_apt(result: Completion) -> Result<Completion, ExecutionError> {
    let stderr = String::from_utf8_lossy(&result.stderr);
    match result.code {
        Some(0) => Ok(result),
        _ if stderr.contains("Could not get lock") || stderr.contains("Unable to acquire") => {
            Err(ExecutionError::LockBusy)
        }
        _ if stderr.contains("dpkg was interrupted") => Err(ExecutionError::Interrupted),
        None => Err(ExecutionError::Interrupted),
        _ => Err(ExecutionError::Failed(result)),
    }
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
