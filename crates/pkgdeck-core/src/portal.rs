//! Host commands from the Flatpak: the Flatpak portal's `HostCommand`, over
//! one session-bus connection the whole app shares.
//!
//! `flatpak-spawn --host` opens a new bus connection for every command. The
//! sandbox's bus proxy turns connections away when too many arrive at once
//! ("Can't find bus: … Resource temporarily unavailable"), which checking
//! every source at the same time did. One connection never piles up.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use futures_lite::StreamExt;
use zbus::message::Type;
use zbus::MatchRule;
use zbus::{Connection, MessageStream};

const DESTINATION: &str = "org.freedesktop.Flatpak";
const PATH: &str = "/org/freedesktop/Flatpak/Development";
const INTERFACE: &str = "org.freedesktop.Flatpak.Development";
/// `HostCommand` flag: start from an empty environment.
const CLEAR_ENV: u32 = 1;

pub(crate) const UNAVAILABLE: &str = "Flatpak host bridge is unavailable";

/// Where host commands go: the shared session bus, or (in tests) a fake
/// portal, or nowhere.
#[derive(Clone)]
pub(crate) struct Portal(Route);
#[derive(Clone)]
enum Route {
    Session,
    #[cfg(test)]
    Fixed(Option<Arc<Bus>>),
}
#[rustfmt::skip]
impl std::fmt::Debug for Portal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match &self.0 { Route::Session => "Portal(session)", #[cfg(test)] Route::Fixed(_) => "Portal(fake)" })
    }
}

/// A program to run on the host. `env: None` keeps the environment the
/// host's Flatpak session helper has; otherwise the program gets exactly it.
#[derive(Clone, Debug)]
pub(crate) struct HostProgram {
    pub(crate) argv: Vec<OsString>,
    pub(crate) env: Option<BTreeMap<OsString, OsString>>,
    portal: Portal,
}

impl Portal {
    pub(crate) fn session() -> Self {
        Self(Route::Session)
    }

    /// The program, if host commands can run at all.
    pub(crate) fn program(
        &self,
        argv: Vec<OsString>,
        env: Option<BTreeMap<OsString, OsString>>,
    ) -> Option<HostProgram> {
        self.bus().ok()?;
        Some(HostProgram {
            argv,
            env,
            portal: self.clone(),
        })
    }

    fn bus(&self) -> io::Result<Arc<Bus>> {
        match &self.0 {
            Route::Session => shared(),
            #[cfg(test)]
            Route::Fixed(bus) => bus
                .clone()
                .filter(|bus| !bus.lost())
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, UNAVAILABLE)),
        }
    }
}

impl HostProgram {
    /// Start it with `stdio` as its standard input, output and error. With
    /// `retry`, a dropped bus connection is made again and the start tried
    /// again: fine for reads, but a write might have started already.
    pub(crate) fn start(&self, stdio: [OwnedFd; 3], retry: bool) -> io::Result<HostChild> {
        self.start_with_wait(stdio, retry, std::thread::sleep)
    }

    fn start_with_wait(
        &self,
        stdio: [OwnedFd; 3],
        retry: bool,
        mut wait: impl FnMut(Duration),
    ) -> io::Result<HostChild> {
        let mut attempt = 0;
        loop {
            let bus = self.portal.bus()?;
            match bus.start(&self.argv, self.env.as_ref(), &stdio) {
                Ok(pid) => {
                    return Ok(HostChild {
                        pid,
                        bus,
                        status: None,
                        #[cfg(test)]
                        started: Instant::now(),
                    })
                }
                Err(error) if retry && attempt < 3 && transient(&error) => {
                    attempt += 1;
                    if let zbus::Error::InputOutput(_) = error {
                        bus.lose();
                    }
                    wait(Duration::from_millis(50 << attempt));
                }
                Err(error) => return Err(io_error(error)),
            }
        }
    }
}

/// The connection every host command shares; a lost one is made again.
fn shared() -> io::Result<Arc<Bus>> {
    static SHARED: Mutex<Option<Arc<Bus>>> = Mutex::new(None);
    share(&SHARED, Path::new("/.flatpak-info"), Connection::session)
}

/// The bus in `slot`, opened with `open` when there is none or it was lost.
/// `info` is the file only a real sandbox has.
fn share<F>(
    slot: &Mutex<Option<Arc<Bus>>>,
    info: &Path,
    open: impl Fn() -> F,
) -> io::Result<Arc<Bus>>
where
    F: std::future::Future<Output = zbus::Result<Connection>>,
{
    // Held while connecting, so commands starting together share one try.
    let mut slot = slot.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(bus) = slot.as_ref().filter(|bus| !bus.lost()) {
        return Ok(bus.clone());
    }
    // Outside a real sandbox the host's own portal would run commands for
    // a copy that only thinks it is a Flatpak.
    if !info.exists() {
        return Err(io::Error::new(io::ErrorKind::NotConnected, UNAVAILABLE));
    }
    let bus = connect(open).and_then(Bus::open).map_err(|error| {
        io::Error::new(
            io::ErrorKind::NotConnected,
            format!("{UNAVAILABLE}: {error}"),
        )
    })?;
    *slot = Some(bus.clone());
    Ok(bus)
}

fn connect<F>(open: impl Fn() -> F) -> zbus::Result<Connection>
where
    F: std::future::Future<Output = zbus::Result<Connection>>,
{
    connect_with_wait(open, std::thread::sleep)
}

fn connect_with_wait<F>(
    open: impl Fn() -> F,
    mut wait: impl FnMut(Duration),
) -> zbus::Result<Connection>
where
    F: std::future::Future<Output = zbus::Result<Connection>>,
{
    let mut attempt = 0;
    loop {
        match zbus::block_on(open()) {
            Err(error) if attempt < 5 && transient(&error) => {
                attempt += 1;
                wait(Duration::from_millis(20 << attempt));
            }
            result => return result,
        }
    }
}

/// Whether trying again could work: the connection broke or was turned
/// away, or the portal didn't answer. A portal that answered with an error
/// (no such program) gives the same answer again.
fn transient(error: &zbus::Error) -> bool {
    match error {
        zbus::Error::InputOutput(_) | zbus::Error::Connection(_, _) => true,
        zbus::Error::FDO(error) => transient_name(zbus::DBusError::name(error.as_ref()).as_str()),
        zbus::Error::MethodError(name, _, _) => transient_name(name.as_str()),
        _ => false,
    }
}

fn transient_name(name: &str) -> bool {
    matches!(
        name,
        "org.freedesktop.DBus.Error.NoReply"
            | "org.freedesktop.DBus.Error.ServiceUnknown"
            | "org.freedesktop.DBus.Error.NameHasNoOwner"
            | "org.freedesktop.DBus.Error.LimitsExceeded"
            | "org.freedesktop.DBus.Error.Disconnected"
            | "org.freedesktop.DBus.Error.Timeout"
            | "org.freedesktop.DBus.Error.TimedOut"
    )
}

fn io_error(error: zbus::Error) -> io::Error {
    match error {
        // "Failed to start command: Failed to execute child process …"
        zbus::Error::MethodError(_, Some(message), _) => io::Error::other(message),
        zbus::Error::FDO(error) => io::Error::other(
            zbus::DBusError::description(error.as_ref())
                .filter(|message| !message.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| error.to_string()),
        ),
        zbus::Error::InputOutput(error) | zbus::Error::Connection(error, _) => {
            io::Error::new(error.kind(), error.to_string())
        }
        error => io::Error::other(error.to_string()),
    }
}

/// Lost the connection to the portal, so a command's end can't be known.
fn lost() -> io::Error {
    io::Error::new(
        io::ErrorKind::ConnectionAborted,
        "lost the connection to the Flatpak host bridge",
    )
}

#[cfg(test)]
thread_local! {
    static FAIL_LISTENER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn fail_the_next_listener() {
    FAIL_LISTENER.with(|flag| flag.set(true));
}

/// One connection to the portal and what it said about commands ending.
pub(crate) struct Bus {
    connection: Connection,
    state: Mutex<State>,
    changed: Condvar,
}
#[derive(Default)]
struct State {
    /// Wait statuses of commands that ended and nobody collected yet.
    ended: HashMap<u32, i32>,
    /// Commands nobody waits for any more; their end is dropped.
    abandoned: HashSet<u32>,
    lost: bool,
}

/// A panicked holder must not stick every later command.
#[inline(never)]
fn recover<T>(result: Result<T, std::sync::PoisonError<T>>) -> T {
    result.unwrap_or_else(|poison| poison.into_inner())
}

impl Bus {
    fn open(connection: Connection) -> zbus::Result<Arc<Self>> {
        // Listen before the first command, so no end is missed.
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .path(PATH)
            .interface(INTERFACE)
            .member("HostCommandExited")
            .build()?;
        let ends =
            MessageStream::for_match_rule(rule, &connection, std::num::NonZeroUsize::new(1024));
        let ends = zbus::block_on(ends)?;
        let bus = Arc::new(Self {
            connection,
            state: Mutex::default(),
            changed: Condvar::new(),
        });
        let weak = Arc::downgrade(&bus);
        Self::start_listener(ends, weak)?;
        Ok(bus)
    }

    fn start_listener(
        mut ends: MessageStream,
        bus: Weak<Self>,
    ) -> zbus::Result<std::thread::JoinHandle<()>> {
        spawn_listener(move || {
            Self::listen(&mut ends, &bus);
            // When the listener returns, no more exit signals can reach
            // waiters. Release them even if it received none at all.
            if let Some(bus) = bus.upgrade() {
                bus.lose();
            }
        })
        .map_err(|error| zbus::Error::InputOutput(Arc::new(error)))
    }

    fn listen(ends: &mut MessageStream, bus: &Weak<Self>) {
        while let Some(message) = zbus::block_on(ends.next()) {
            let (Ok(message), Some(bus)) = (message, bus.upgrade()) else {
                break;
            };
            if let Ok((pid, status)) = message.body().deserialize::<(u32, u32)>() {
                bus.ended(pid, status as i32);
            }
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        recover(self.state.lock())
    }

    fn lost(&self) -> bool {
        self.state().lost
    }

    fn lose(&self) {
        self.state().lost = true;
        self.changed.notify_all();
    }

    fn ended(&self, pid: u32, status: i32) {
        let mut state = self.state();
        if !state.abandoned.remove(&pid) {
            state.ended.insert(pid, status);
        }
        drop(state);
        self.changed.notify_all();
    }

    fn wait_for_exit<'a>(
        &self,
        state: std::sync::MutexGuard<'a, State>,
        pid: u32,
        deadline: Option<Instant>,
    ) -> std::sync::MutexGuard<'a, State> {
        match deadline {
            None => recover(self.changed.wait(state)),
            Some(deadline) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let (state, timeout) = recover(self.changed.wait_timeout(state, remaining));
                assert!(
                    !timeout.timed_out() || state.lost || state.ended.contains_key(&pid),
                    "test host command never reported an exit or a disconnect"
                );
                state
            }
        }
    }

    fn start(
        &self,
        argv: &[OsString],
        env: Option<&BTreeMap<OsString, OsString>>,
        stdio: &[OwnedFd; 3],
    ) -> zbus::Result<u32> {
        // GLib reads these byte strings up to their NUL.
        let bytes = |text: &OsStr| {
            let mut bytes = text.as_bytes().to_vec();
            bytes.push(0);
            bytes
        };
        let argv: Vec<Vec<u8>> = argv.iter().map(|arg| bytes(arg)).collect();
        let fds: HashMap<u32, zbus::wire::Fd<'_>> = stdio
            .iter()
            .enumerate()
            .map(|(number, fd)| (number as u32, zbus::wire::Fd::from(fd)))
            .collect();
        let variables: HashMap<String, String> = env
            .into_iter()
            .flatten()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.to_string_lossy().into_owned(),
                )
            })
            .collect();
        let flags = if env.is_some() { CLEAR_ENV } else { 0 };
        let reply = zbus::block_on(self.connection.call_method(
            Some(DESTINATION),
            PATH,
            Some(INTERFACE),
            "HostCommand",
            &(bytes(OsStr::new("/")), argv, fds, variables, flags),
        ))?;
        reply.body().deserialize()
    }

    fn signal(&self, pid: u32, signal: i32) -> io::Result<()> {
        // Host commands lead their own process group, so the group is
        // the command and whatever it started.
        zbus::block_on(self.connection.call_method(
            Some(DESTINATION),
            PATH,
            Some(INTERFACE),
            "HostCommandSignal",
            &(pid, signal as u32, true),
        ))
        .map(drop)
        .map_err(io_error)
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        // Ends the listening thread, which holds the connection too.
        let _ = zbus::block_on(self.connection.clone().close());
    }
}

fn spawn_listener(run: impl FnOnce() + Send + 'static) -> io::Result<std::thread::JoinHandle<()>> {
    #[cfg(test)]
    if FAIL_LISTENER.with(|flag| flag.replace(false)) {
        return Err(io::Error::other("the host-command listener did not start"));
    }
    std::thread::Builder::new()
        .name("pkgdeck-host-commands".into())
        .spawn(run)
}

/// A command running on the host.
pub(crate) struct HostChild {
    pid: u32,
    bus: Arc<Bus>,
    status: Option<ExitStatus>,
    #[cfg(test)]
    started: Instant,
}

impl HostChild {
    pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.status.is_none() {
            let mut state = self.bus.state();
            match state.ended.remove(&self.pid) {
                Some(status) => self.status = Some(ExitStatus::from_raw(status)),
                None if state.lost => return Err(lost()),
                None => (),
            }
        }
        Ok(self.status)
    }

    /// A fake host write must fail its test if it never reports an exit.
    /// Check this in the caller when a poll leaves the command pending.
    #[cfg(test)]
    pub(crate) fn check_fixture_deadline(&self) -> io::Result<()> {
        if self.started.elapsed() >= TEST_COMMAND_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "test host command never reported an exit or a disconnect",
            ));
        }
        Ok(())
    }

    pub(crate) fn wait(&mut self) -> io::Result<ExitStatus> {
        if let Some(status) = self.status {
            return Ok(status);
        }
        let mut state = self.bus.state();
        let deadline = cfg!(test).then(|| Instant::now() + TEST_COMMAND_LIMIT);
        loop {
            if let Some(status) = state.ended.remove(&self.pid) {
                let status = ExitStatus::from_raw(status);
                self.status = Some(status);
                return Ok(status);
            }
            if state.lost {
                return Err(lost());
            }
            state = self.bus.wait_for_exit(state, self.pid, deadline);
        }
    }

    /// Whether it ended (or can't be followed any more), without
    /// collecting its status.
    pub(crate) fn ended(&self) -> bool {
        let state = self.bus.state();
        self.status.is_some() || state.lost || state.ended.contains_key(&self.pid)
    }

    /// Send `signal` to its process group. Root's processes refuse it.
    pub(crate) fn signal(&self, signal: rustix::process::Signal) -> io::Result<()> {
        if self.status.is_some() {
            return Ok(());
        }
        self.bus.signal(self.pid, signal.as_raw())
    }
}

const TEST_COMMAND_LIMIT: Duration = Duration::from_secs(10);

impl Drop for HostChild {
    fn drop(&mut self) {
        if self.status.is_some() {
            return;
        }
        let mut state = self.bus.state();
        if state.ended.remove(&self.pid).is_none() && !state.lost {
            // A later command can get the same PID.
            state.abandoned.insert(self.pid);
        }
    }
}

/// A portal on a private connection that runs `bridge` here, given the
/// arguments `flatpak-spawn` would get, so tests can fake the host.
#[cfg(test)]
pub(crate) fn fake(bridge: &Path) -> Portal {
    if !bridge.is_file() {
        return Portal(Route::Fixed(None));
    }
    let peer = fake::Peer::new(bridge, Vec::new());
    Portal(Route::Fixed(Some(Bus::open(peer.client).unwrap())))
}

/// A fake host bridge in `dir` that runs the program here, dropping the
/// `flatpak-spawn` options the fake portal adds.
#[cfg(test)]
pub(crate) fn fake_bridge(dir: &Path) -> std::path::PathBuf {
    let bridge = dir.join("spawn");
    crate::test_support::write_executable(
        &bridge,
        "#!/bin/sh\nwhile [ \"${1#--}\" != \"$1\" ]; do\n  case \"$1\" in --env=*) export \"${1#--env=}\";; esac\n  shift\ndone\nexec \"$@\"\n",
    )
    .unwrap();
    bridge
}

#[cfg(test)]
mod fake {
    use super::*;
    use std::os::unix::net::UnixStream;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use zbus::connection::Builder;

    type HostCommand = (
        Vec<u8>,
        Vec<Vec<u8>>,
        HashMap<u32, zbus::wire::OwnedFd>,
        HashMap<String, String>,
        u32,
    );
    type Children = Arc<Mutex<HashSet<u32>>>;

    /// A connection to a fake portal.
    pub(super) struct Peer {
        pub(super) client: Connection,
        /// The sockets under each end, to break the connection.
        pub(super) client_end: UnixStream,
        pub(super) server_end: UnixStream,
        /// The portal's end. Held, it stays open after the portal stops.
        pub(super) server: Connection,
        /// Signals and cleanup must only reach the fixture's own children.
        pub(super) children: Children,
    }

    impl Peer {
        /// A portal that runs `bridge`, after turning the first commands
        /// down with the errors in `refusals`.
        pub(super) fn new(bridge: &Path, refusals: Vec<&'static str>) -> Self {
            let (client, server) = UnixStream::pair().unwrap();
            let client_end = client.try_clone().unwrap();
            let server_end = server.try_clone().unwrap();
            let guid = zbus::Guid::generate();
            let server = std::thread::spawn(move || {
                zbus::block_on(Builder::unix_stream(server).server(guid).p2p().build()).unwrap()
            });
            let client = zbus::block_on(Builder::unix_stream(client).p2p().build()).unwrap();
            let server = server.join().unwrap();
            // Listening before the first call: a message nobody listens for
            // yet is dropped.
            let calls = MessageStream::from(&server);
            let bridge = bridge.to_owned();
            let held = server.clone();
            let children = Children::default();
            let owned = Arc::clone(&children);
            std::thread::spawn(move || serve(&server, calls, &bridge, refusals, &owned));
            Self {
                client,
                client_end,
                server_end,
                server: held,
                children,
            }
        }
    }

    fn serve(
        connection: &Connection,
        mut calls: MessageStream,
        bridge: &Path,
        refusals: Vec<&'static str>,
        children: &Children,
    ) {
        let mut refusals = refusals.into_iter();
        let mut reported_missing_bridge = false;
        // Set once the client retries a gone bridge: the private bus ends.
        let mut retried_gone_bridge = false;
        while let Some(message) = (!retried_gone_bridge)
            .then(|| zbus::block_on(calls.next()))
            .flatten()
        {
            let Ok(message) = message else { break };
            let header = message.header();
            // Only HostCommand and HostCommandSignal get called.
            let _ = if header.member().map(|member| member.as_str()) == Some("HostCommand") {
                let call: HostCommand = message.body().deserialize().unwrap();
                match refusals.next() {
                    Some(name) => {
                        zbus::block_on(connection.reply_error(&header, name, &"turned down"))
                    }
                    None => match start(connection, bridge, call, children) {
                        Ok(pid) => zbus::block_on(connection.reply(&header, &pid)),
                        Err(error) => {
                            // Give the client the real spawn error, and end
                            // the private bus if it retries a gone bridge.
                            let gone = error.kind() == io::ErrorKind::NotFound && !bridge.exists();
                            retried_gone_bridge =
                                gone && std::mem::replace(&mut reported_missing_bridge, true);
                            zbus::block_on(connection.reply_error(
                                &header,
                                "org.freedesktop.DBus.Error.Failed",
                                &format!("Failed to start command: {error}"),
                            ))
                        }
                    },
                }
            } else {
                let (pid, signal, _): (u32, u32, bool) = message.body().deserialize().unwrap();
                let result = i32::try_from(signal)
                    .ok()
                    .and_then(rustix::process::Signal::from_named_raw)
                    .ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidInput, "invalid fixture signal")
                    })
                    .and_then(|signal| signal_child(children, pid, signal));
                match result {
                    Ok(()) => zbus::block_on(connection.reply(&header, &())),
                    Err(error) => zbus::block_on(connection.reply_error(
                        &header,
                        "org.freedesktop.DBus.Error.Failed",
                        &error.to_string(),
                    )),
                }
            };
        }
    }
    pub(super) fn signal_child(
        children: &Children,
        id: u32,
        signal: rustix::process::Signal,
    ) -> io::Result<()> {
        let owned = recover(children.lock());
        let pid = i32::try_from(id)
            .ok()
            .and_then(rustix::process::Pid::from_raw)
            .filter(|_| owned.contains(&id))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "PID does not belong to the fixture",
                )
            })?;
        rustix::process::kill_process_group(pid, signal)?;
        Ok(())
    }
    fn start(
        connection: &Connection,
        bridge: &Path,
        call: HostCommand,
        children: &Children,
    ) -> io::Result<u32> {
        let (directory, argv, mut fds, env, flags) = call;
        let text = |mut bytes: Vec<u8>| {
            assert_eq!(bytes.pop(), Some(0), "byte strings end in NUL");
            OsString::from(OsStr::from_bytes(&bytes))
        };
        let mut command = Command::new(bridge);
        command.arg("--host");
        if flags & CLEAR_ENV != 0 {
            command.arg("--clear-env");
        }
        let mut directory_arg = OsString::from("--directory=");
        directory_arg.push(text(directory));
        command.arg(directory_arg);
        let env: BTreeMap<_, _> = env.into_iter().collect();
        for (name, value) in env {
            command.arg(format!("--env={name}={value}"));
        }
        command.args(argv.into_iter().map(text));
        let mut stdio = |number: u32| {
            fds.remove(&number)
                .map(|fd| Stdio::from(OwnedFd::from(fd)))
                .unwrap_or_else(Stdio::null)
        };
        command
            .stdin(stdio(0))
            .stdout(stdio(1))
            .stderr(stdio(2))
            .process_group(0);
        let mut child = command.spawn()?;
        // The pipe ends this side had close with the command, as on the
        // real host: the caller only sees the end of output when it exits.
        drop(command);
        let pid = child.id();
        recover(children.lock()).insert(pid);
        let children = Arc::clone(children);
        let connection = connection.clone();
        std::thread::spawn(move || {
            let status = loop {
                // Stop accepting signals before the OS can reuse the PID.
                {
                    let mut owned = recover(children.lock());
                    if let Some(status) = child.try_wait().expect("reap the fake command") {
                        owned.remove(&pid);
                        break status;
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            let _ = zbus::block_on(connection.emit_signal(
                None::<&str>,
                PATH,
                INTERFACE,
                "HostCommandExited",
                &(pid, status.into_raw() as u32),
            ));
        });
        Ok(pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::net::Shutdown;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pkgdeck-portal-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn null() -> [OwnedFd; 3] {
        std::array::from_fn(|_| std::fs::File::open("/dev/null").unwrap().into())
    }

    fn program(portal: &Portal, script: &str) -> HostProgram {
        let argv = vec!["/bin/sh".into(), "-c".into(), script.into()];
        portal.program(argv, None).unwrap()
    }

    fn portal(peer: fake::Peer) -> Portal {
        Portal(Route::Fixed(Some(Bus::open(peer.client).unwrap())))
    }

    #[rustfmt::skip]
    fn bus_of(portal: &Portal) -> Arc<Bus> {
        let Route::Fixed(Some(bus)) = &portal.0 else { unreachable!("fake portal") };
        Arc::clone(bus)
    }

    fn method_error(name: &str) -> zbus::Error {
        method_error_reply(name).into()
    }

    fn method_error_reply(name: &str) -> zbus::Message {
        let message = zbus::Message::method_call("/", "Call")
            .build(&())
            .expect("fixture call message");
        zbus::Message::error(&message.header(), name)
            .build(&())
            .expect("fixture error reply")
    }

    fn broken() -> zbus::Error {
        zbus::Error::InputOutput(Arc::new(io::Error::from(io::ErrorKind::WouldBlock)))
    }

    #[test]
    fn the_listener_thread_can_fail_to_start() {
        let dir = dir();
        let bridge = fake_bridge(&dir);
        let peer = fake::Peer::new(&bridge, Vec::new());
        struct ClearFail;
        impl Drop for ClearFail {
            fn drop(&mut self) {
                FAIL_LISTENER.with(|flag| flag.set(false));
            }
        }
        let _clear = ClearFail;
        fail_the_next_listener();
        let error = Bus::open(peer.client)
            .err()
            .map(|error| error.to_string())
            .expect("the listener thread was started");
        assert!(error.contains("did not start"), "{error}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_host_command_end_that_is_not_a_status_is_ignored() {
        let dir = dir();
        let bridge = fake_bridge(&dir);
        let peer = fake::Peer::new(&bridge, Vec::new());
        let server = peer.server.clone();
        let portal = portal(peer);
        zbus::block_on(server.emit_signal(
            None::<&str>,
            PATH,
            INTERFACE,
            "HostCommandExited",
            &"not-a-pair",
        ))
        .unwrap();
        let mut child = program(&portal, "exit 0").start(null(), false).unwrap();
        assert!(child.wait().unwrap().success());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_panicked_waiter_does_not_stick_the_portal() {
        let dir = dir();
        let bridge = fake_bridge(&dir);
        let portal = fake(&bridge);
        let bus = bus_of(&portal);
        let bus2 = Arc::clone(&bus);
        let panicked = std::thread::spawn(move || {
            let _guard = bus2.state();
            panic!("poison the portal lock");
        })
        .join();
        assert!(panicked.is_err());
        assert!(!bus.lost());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn portals_say_where_commands_go() {
        let dir = dir();
        let bridge = fake_bridge(&dir);
        assert_eq!(format!("{:?}", Portal::session()), "Portal(session)");
        assert_eq!(format!("{:?}", fake(&bridge)), "Portal(fake)");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn turned_away_starts_are_tried_again_only_when_asked() {
        let dir = dir();
        let bridge = fake_bridge(&dir);
        let busy = "org.freedesktop.DBus.Error.LimitsExceeded";

        let again = portal(fake::Peer::new(&bridge, vec![busy, busy]));
        let mut waits = Vec::new();
        let mut child = program(&again, "exit 3")
            .start_with_wait(null(), true, |delay| waits.push(delay.as_millis()))
            .expect("the third attempt starts the fixture child");
        assert_eq!(waits, [100, 200]);
        assert_eq!(child.wait().unwrap().code(), Some(3));

        let once = portal(fake::Peer::new(&bridge, vec![busy]));
        let error = program(&once, "exit 0").start(null(), false).err().unwrap();
        assert_eq!(error.to_string(), "turned down");
        // Its next start works: the connection stays.
        let mut child = program(&once, "exit 0").start(null(), false).unwrap();
        assert!(child.wait().unwrap().success());

        let never = portal(fake::Peer::new(&bridge, vec![busy; 4]));
        let error = program(&never, "exit 0").start(null(), true).err().unwrap();
        assert_eq!(error.to_string(), "turned down");

        let failed = "org.freedesktop.DBus.Error.Failed";
        let final_answer = portal(fake::Peer::new(&bridge, vec![failed]));
        let error = program(&final_answer, "exit 0")
            .start(null(), true)
            .err()
            .unwrap();
        assert_eq!(error.to_string(), "turned down");
        assert!(program(&final_answer, "exit 0").start(null(), true).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_observed_read_can_retry_a_busy_start_but_a_write_cannot() {
        use crate::{process, spawn::Launch};

        let dir = dir();
        let bridge = fake_bridge(&dir);
        let busy = "org.freedesktop.DBus.Error.LimitsExceeded";
        let cancel = process::Cancellation::default();
        let limits = process::Limits::default();
        let call = |route, write| {
            process::run(
                Launch::host(program(route, "printf 'the fake command ran\n'; exit 3")),
                limits,
                &cancel,
                write,
            )
        };

        let read = portal(fake::Peer::new(&bridge, vec![busy]));
        let result = call(&read, false).expect("a read can try the host again");
        assert_eq!(result.code, Some(3));
        assert_eq!(result.stdout, b"the fake command ran\n");

        let write = portal(fake::Peer::new(&bridge, vec![busy]));
        let result = call(&write, true).expect_err("a write must never retry an ambiguous start");
        assert!(
            matches!(result, process::ExecutionError::Io(message) if message.contains("turned down"))
        );
        let next = call(&write, true).expect("a new write can use the same connection");
        assert_eq!(next.code, Some(3));
        assert_eq!(next.stdout, b"the fake command ran\n");
        std::fs::remove_dir_all(dir).expect("remove the private fake portal");
    }

    #[test]
    fn a_broken_connection_is_given_up_not_retried_forever() {
        let dir = dir();
        let bridge = fake_bridge(&dir);
        let peer = fake::Peer::new(&bridge, Vec::new());
        let end = peer.client_end.try_clone().unwrap();
        // The portal's end stays open, so only the start finds the break.
        // Closed, it could tell the listener first, and the start would
        // never try.
        let _portal_end = peer.server.clone();
        let broken = portal(peer);
        let started = program(&broken, "exit 0");
        end.shutdown(Shutdown::Write).unwrap();
        let error = started.start(null(), true).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::NotConnected);
        assert!(broken.program(vec!["/bin/true".into()], None).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn commands_cant_be_followed_once_the_connection_ends() {
        let dir = dir();
        let bridge = fake_bridge(&dir);
        let peer = fake::Peer::new(&bridge, Vec::new());
        let end = peer.server_end.try_clone().unwrap();
        let children = Arc::clone(&peer.children);
        let portal = portal(peer);
        let mut child = program(&portal, "sleep 30").start(null(), false).unwrap();
        let pid = *recover(children.lock())
            .iter()
            .next()
            .expect("the fixture started a host command");
        assert_eq!(child.try_wait().expect("the command started"), None);
        end.shutdown(Shutdown::Both)
            .expect("disconnect the started command");
        // A broken listener must fail this test without stranding the fake
        // host command or waiting forever for a signal no one will send.
        let deadline = Instant::now() + Duration::from_secs(5);
        let observed = std::iter::repeat_with(|| {
            std::thread::sleep(Duration::from_millis(5));
            child.try_wait()
        })
        .find(|result| !matches!(result, Ok(None)) || Instant::now() >= deadline)
        .expect("polling goes on until it finds an answer");
        fake::signal_child(&children, pid, rustix::process::Signal::KILL)
            .expect("stop the fake command");
        assert_eq!(child.pid, pid, "the portal returns the command it started");
        let error = observed.expect_err("a lost connection must reach the caller");
        assert_eq!(error.kind(), io::ErrorKind::ConnectionAborted);
        let error = child.wait().expect_err("waiting reports the same loss");
        assert_eq!(error.kind(), io::ErrorKind::ConnectionAborted);
        assert_eq!(
            child.try_wait().err().unwrap().kind(),
            io::ErrorKind::ConnectionAborted
        );
        assert!(child.ended());
        drop(child);
        assert!(portal.program(vec!["/bin/true".into()], None).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_test_poll_deadline_refuses_a_silent_portal() {
        let peer = fake::Peer::new(Path::new("/bin/false"), Vec::new());
        let child = HostChild {
            pid: 0,
            bus: Bus::open(peer.client).expect("open the fake portal"),
            status: None,
            started: Instant::now() - TEST_COMMAND_LIMIT,
        };
        let error = child
            .check_fixture_deadline()
            .expect_err("an expired fixture command cannot keep waiting");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn dropping_the_bus_closes_the_connection_held_by_the_listener() {
        let peer = fake::Peer::new(Path::new("/bin/false"), Vec::new());
        let observer = peer.client.clone();
        let bus = Bus::open(peer.client).expect("open the fake portal");
        assert!(!observer.is_closed());
        drop(bus);
        assert!(
            observer.is_closed(),
            "the fake connection is closed on drop"
        );
    }

    #[test]
    fn a_reused_pid_observes_only_the_new_commands_exit() {
        let peer = fake::Peer::new(Path::new("/bin/false"), Vec::new());
        let bus = Bus::open(peer.client).expect("open the fake portal");
        // The fake portal reports both uses of one command ID. No OS
        // processes are started or signalled with either fixture ID.
        for (pid, already_ended) in [(101, false), (102, true)] {
            let child_with_pid = || HostChild {
                pid,
                bus: Arc::clone(&bus),
                status: None,
                started: Instant::now(),
            };
            let first = child_with_pid();
            if already_ended {
                bus.ended(pid, 2 << 8);
            }
            assert_eq!(first.ended(), already_ended);
            drop(first);
            if !already_ended {
                bus.ended(pid, 2 << 8);
            }
            let mut second = child_with_pid();
            assert!(!second.ended());
            assert_eq!(second.try_wait().expect("poll the new command"), None);
            bus.ended(pid, 3 << 8);
            assert!(second.ended());
            let status = second
                .try_wait()
                .expect("poll the new exit")
                .expect("collect only the new exit");
            assert_eq!(status.code(), Some(3));
        }
    }

    #[test]
    fn a_collected_command_answers_from_what_it_knows() {
        let dir = dir();
        let bridge = fake_bridge(&dir);
        let portal = fake(&bridge);
        let mut child = program(&portal, "exit 3").start(null(), false).unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(3));
        assert_eq!(child.wait().unwrap().code(), Some(3));
        child.signal(rustix::process::Signal::TERM).unwrap();

        // Ended but not collected: the host has nothing left to signal.
        let gone = program(&portal, "exit 0").start(null(), false).unwrap();
        // Each line runs however fast it ends, so coverage never flakes.
        assert!(
            (0..1000).any(|_| {
                std::thread::sleep(Duration::from_millis(10));
                gone.ended()
            }),
            "the portal did not report the exited command"
        );
        assert!(gone.signal(rustix::process::Signal::TERM).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_waiting_child_wakes_when_its_status_arrives() {
        let dir = dir();
        let bridge = fake_bridge(&dir);
        let portal = fake(&bridge);
        let bus = bus_of(&portal);
        for (pid, deadline) in [(1, None), (2, Some(Instant::now() + TEST_COMMAND_LIMIT))] {
            let bus = Arc::clone(&bus);
            let (status, received) = std::sync::mpsc::channel();
            let waiter = std::thread::spawn(move || {
                let mut state = bus.state();
                let notify = Arc::clone(&bus);
                // The notifier cannot take the state lock until the wait
                // releases it, so even a fast reply exercises the wait.
                let notifier = std::thread::spawn(move || notify.ended(pid, 3 << 8));
                while !state.ended.contains_key(&pid) {
                    state = bus.wait_for_exit(state, pid, deadline);
                }
                let code = state
                    .ended
                    .remove(&pid)
                    .and_then(|raw| ExitStatus::from_raw(raw).code());
                notifier.join().expect("the portal reported the exit");
                status.send(code).expect("return the collected status");
            });
            assert_eq!(
                received
                    .recv_timeout(TEST_COMMAND_LIMIT)
                    .expect("the portal wakes the child"),
                Some(3)
            );
            waiter.join().expect("the waiter exits");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_fake_portal_refuses_invalid_signals_and_unknown_children() {
        let dir = dir();
        let bridge = fake_bridge(&dir);
        let portal = fake(&bridge);
        let bus = bus_of(&portal);
        let error = bus.signal(0, 0).expect_err("invalid signal");
        assert!(
            error.to_string().contains("invalid fixture signal"),
            "{error}"
        );
        let error = bus
            .signal(0, rustix::process::Signal::TERM.as_raw())
            .expect_err("unknown child");
        assert!(
            error.to_string().contains("does not belong to the fixture"),
            "{error}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_shared_connection_is_made_once_and_again_when_lost() {
        let dir = dir();
        let bridge = fake_bridge(&dir);
        let info = dir.join("flatpak-info");
        std::fs::write(&info, "").unwrap();
        let slot = Mutex::new(None);
        let tries = Cell::new(0);
        let open = || {
            tries.set(tries.get() + 1);
            std::future::ready(if tries.get() % 3 == 0 {
                Ok(fake::Peer::new(&bridge, Vec::new()).client)
            } else {
                Err(broken())
            })
        };
        // Turned away twice, then connected.
        let bus = share(&slot, &info, open).unwrap();
        assert_eq!(tries.get(), 3);
        assert!(Arc::ptr_eq(&bus, &share(&slot, &info, open).unwrap()));
        assert_eq!(tries.get(), 3);
        bus.lose();
        let again = share(&slot, &info, open).unwrap();
        assert!(!Arc::ptr_eq(&bus, &again));
        assert_eq!(tries.get(), 6);

        // Not a sandbox: no host commands.
        let error = share(&Mutex::new(None), &dir.join("missing"), open)
            .err()
            .unwrap();
        assert_eq!(error.to_string(), UNAVAILABLE);
        assert_eq!(tries.get(), 6);

        let refused = Cell::new(false);
        let error = share(&Mutex::new(None), &info, || {
            let retried = refused.replace(true);
            let client = retried.then(|| fake::Peer::new(&bridge, Vec::new()).client);
            std::future::ready(client.ok_or(zbus::Error::Unsupported))
        })
        .err()
        .expect("a permanent rejection is not retried");
        assert_eq!(error.kind(), io::ErrorKind::NotConnected);
        assert!(error.to_string().starts_with(UNAVAILABLE), "{error}");

        let tries = Cell::new(0);
        let mut waits = Vec::new();
        let error = connect_with_wait(
            || {
                tries.set(tries.get() + 1);
                // A mutant that ignores the cap must stop at the fake's
                // seventh answer so the test reports the unexpected success.
                let client =
                    (tries.get() == 7).then(|| fake::Peer::new(&bridge, Vec::new()).client);
                std::future::ready(client.ok_or_else(broken))
            },
            |delay| waits.push(delay.as_millis()),
        )
        .expect_err("the six failed attempts exhaust the connection retries");
        assert!(transient(&error));
        assert_eq!(tries.get(), 6);
        assert_eq!(waits, [40, 80, 160, 320, 640]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_errors_that_could_pass_are_tried_again() {
        for name in [
            "NoReply",
            "ServiceUnknown",
            "NameHasNoOwner",
            "LimitsExceeded",
            "Disconnected",
            "Timeout",
            "TimedOut",
        ] {
            let error = method_error(&format!("org.freedesktop.DBus.Error.{name}"));
            assert!(transient(&error), "{name}");
        }
        let connection = zbus::Error::Connection(
            Arc::new(io::Error::from(io::ErrorKind::WouldBlock)),
            Box::new(zbus::Address::try_from("unix:path=/missing-bus").unwrap()),
        );
        assert!(transient(&connection));
        assert_eq!(io_error(connection).kind(), io::ErrorKind::WouldBlock);
        assert!(transient(&broken()));
        assert!(!transient(&method_error("org.pkgdeck.CustomError")));
        assert!(!transient(&method_error(
            "org.freedesktop.DBus.Error.Failed"
        )));
        assert!(!transient(&zbus::Error::Unsupported));
    }

    #[test]
    fn connecting_retries_a_temporary_method_error_but_not_a_rejection() {
        let method = |name: &str| {
            // Preserve the raw method reply. Conversion to a zbus Error
            // normalizes standard names into the FDO variant instead.
            zbus::Error::MethodError(
                name.to_owned().try_into().expect("valid owned error name"),
                None,
                method_error_reply(name),
            )
        };
        let replies = std::cell::RefCell::new(
            [
                method("org.freedesktop.DBus.Error.NoReply"),
                method("org.freedesktop.DBus.Error.Failed"),
            ]
            .into_iter(),
        );
        let tries = std::cell::Cell::new(0);
        let result = connect(|| {
            tries.set(tries.get() + 1);
            std::future::ready(Err(replies
                .borrow_mut()
                .next()
                .expect("rejections are not retried")))
        });
        assert_eq!(tries.get(), 2);
        assert!(matches!(result, Err(zbus::Error::MethodError(name, _, _))
            if name.as_str() == "org.freedesktop.DBus.Error.Failed"));
    }

    #[test]
    fn errors_keep_what_went_wrong() {
        assert_eq!(io_error(broken()).kind(), io::ErrorKind::WouldBlock);
        let error = io_error(zbus::Error::Failure("synthetic".into()));
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert!(error.to_string().contains("synthetic"), "{error}");
        // A method error without a message keeps its name.
        let error = io_error(method_error("org.freedesktop.DBus.Error.Failed"));
        assert!(
            error
                .to_string()
                .contains("org.freedesktop.DBus.Error.Failed"),
            "{error}"
        );
        // With one, only the message is kept, whoever named the error.
        for name in [
            "org.freedesktop.DBus.Error.Failed",
            "org.pkgdeck.CustomError",
        ] {
            let call = zbus::Message::method_call("/", "Call").build(&()).unwrap();
            let reply = zbus::Message::error(&call.header(), name)
                .build(&("Failed to start command",))
                .unwrap();
            let error = io_error(reply.into());
            assert_eq!(error.kind(), io::ErrorKind::Other);
            assert_eq!(error.to_string(), "Failed to start command", "{name}");
        }
    }
}
