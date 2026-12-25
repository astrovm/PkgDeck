//! Bounded process supervision. Writes finish under the native manager's lock.
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::process::ExitStatusExt;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

use crate::spawn::{Child, Io, Launch};

/// Receives each line a package manager prints while it runs.
pub type OutputObserver = Arc<dyn Fn(&str) + Send + Sync>;

/// Cancels a running job, and can follow its output: it reaches every
/// command a job runs, so an observer set here sees their output live.
#[derive(Clone, Default)]
pub struct Cancellation {
    flag: Arc<AtomicBool>,
    output: Option<OutputObserver>,
    pub(crate) askpass: Arc<std::sync::OnceLock<Result<crate::host::AskpassRun, ExecutionError>>>,
}
impl std::fmt::Debug for Cancellation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cancellation")
            .field("requested", &self.requested())
            .field("observed", &self.output.is_some())
            .finish()
    }
}
impl Cancellation {
    /// Shared signal flag; handlers only request cancellation.
    pub fn flag(&self) -> Arc<AtomicBool> {
        self.flag.clone()
    }
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Relaxed);
    }
    pub fn requested(&self) -> bool {
        self.flag.load(Ordering::Relaxed)
    }
    /// The same cancellation, with `observer` seeing every line of output
    /// the job's commands print, as they print it.
    pub fn with_output(&self, observer: OutputObserver) -> Self {
        Self {
            output: Some(observer),
            ..self.clone()
        }
    }
    pub(crate) fn observe(&self, line: &str) {
        if let Some(observer) = &self.output {
            observer(line);
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub timeout: Duration,
    pub output_bytes: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
            output_bytes: 128 * 1024,
        }
    }
}

#[derive(serde::Serialize, Clone, Debug, Eq, PartialEq)]
pub struct Completion {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    #[serde(serialize_with = "serialize_output")]
    pub stdout: Vec<u8>,
    #[serde(serialize_with = "serialize_output")]
    pub stderr: Vec<u8>,
    pub truncated: bool,
    /// Cancellation during a write is deferred until the native manager exits.
    pub cancellation_deferred: bool,
}

impl Completion {
    /// Returns `Ok(self)` when the program exited with code 0, or `ExecutionError::Failed`.
    pub(crate) fn require_zero(self) -> Result<Self, ExecutionError> {
        if self.code == Some(0) {
            Ok(self)
        } else {
            Err(ExecutionError::Failed(self))
        }
    }
    /// How the command ended, as the end of a plain sentence: "exited with
    /// code 1: error: …" or "was stopped by signal 9". The reason is the
    /// first meaningful stderr line; the full output stays in the value.
    pub fn outcome(&self) -> String {
        let ended = self.ended();
        match failure_summary(&self.stderr) {
            Some(reason) => format!("{ended}: {reason}"),
            None => ended,
        }
    }
    /// How the program ended, without anything it printed.
    pub fn ended(&self) -> String {
        match (self.code, self.signal) {
            (Some(code), _) => format!("exited with code {code}"),
            (None, Some(signal)) => format!("was stopped by signal {signal}"),
            (None, None) => "was stopped".into(),
        }
    }
    /// Whether the program stopped on a signal it raised itself: a crash,
    /// not a stop from outside such as a shutdown or the OOM killer.
    pub fn crashed(&self) -> bool {
        use rustix::process::Signal;
        self.signal.is_some_and(|signal| {
            [
                Signal::ILL,
                Signal::TRAP,
                Signal::ABORT,
                Signal::BUS,
                Signal::FPE,
                Signal::SEGV,
                Signal::SYS,
            ]
            .iter()
            .any(|crash| crash.as_raw() == signal)
        })
    }
}

/// The stderr line that best explains a failed command: the first line
/// marked as an error (`E:`, `error:`, `fatal:` …) that says more than the
/// marker (Nix prints a bare `error:` before the cause), else the first line that
/// is not a warning or hint, else the first non-empty line. Long lines are
/// shortened and control characters never pass through.
pub fn failure_summary(stderr: &[u8]) -> Option<String> {
    const ERRORS: [&str; 4] = ["e:", "error", "fatal", "npm err"];
    const NOISE: [&str; 6] = ["w:", "warn", "npm warn", "n:", "note:", "hint:"];
    let text = String::from_utf8_lossy(stderr);
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let starts = |line: &str, markers: &[&str]| {
        let line = line.to_ascii_lowercase();
        markers.iter().any(|marker| line.starts_with(marker))
    };
    let bare = |line: &str| {
        line.trim_end_matches(|c: char| c == ':' || c.is_whitespace())
            .chars()
            .all(|c| c.is_ascii_alphabetic())
    };
    let line = lines
        .iter()
        .find(|line| starts(line, &ERRORS) && !bare(line))
        .or_else(|| lines.iter().find(|line| !starts(line, &NOISE)))
        .or_else(|| lines.first())?;
    Some(one_line(line))
}

/// `text` without the " (os error 13)" code Rust adds to a system error.
/// The words before it already say what went wrong.
pub fn without_os_code(text: &str) -> String {
    const CODE: &str = " (os error ";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(CODE) {
        let after = &rest[at + CODE.len()..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        out.push_str(&rest[..at]);
        if digits > 0 && after[digits..].starts_with(')') {
            rest = &after[digits + 1..];
        } else {
            out.push_str(CODE);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// `line` with no control characters, shortened to 300 characters.
pub fn one_line(line: &str) -> String {
    let clean: String = line
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    const LIMIT: usize = 300;
    if clean.chars().count() > LIMIT {
        format!("{}…", clean.chars().take(LIMIT).collect::<String>())
    } else {
        clean
    }
}

fn serialize_output<S: serde::Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&String::from_utf8_lossy(bytes))
}

#[derive(serde::Serialize, Clone, Debug, Eq, PartialEq)]
pub enum ExecutionError {
    Disabled(String),
    Invalid(String),
    Io(String),
    Cancelled,
    TimedOut,
    AuthorizationCancelled,
    AuthorizationDenied,
    LockBusy,
    Interrupted,
    Failed(Completion),
    /// PkgDeck's system helper failed, not the command it was to run: it
    /// didn't start, stopped, or turned the command down.
    Helper(String),
    /// The package manager changed nothing because it couldn't reach a
    /// repository it needs. Its own line, which names the repository.
    Unreachable(String),
    /// PkgDeck runs as root, so it makes no change (see
    /// [`crate::host::ROOT_REFUSAL`]).
    RunsAsRoot,
}
impl std::fmt::Display for ExecutionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disabled(s) | Self::Invalid(s) | Self::Io(s) => f.write_str(s),
            Self::Helper(s) => write!(f, "PkgDeck's system helper failed: {s}"),
            Self::Unreachable(s) => write!(f, "a repository couldn't be reached: {s}"),
            Self::RunsAsRoot => f.write_str(crate::host::ROOT_REFUSAL),
            Self::Cancelled => f.write_str("operation cancelled before completion"),
            Self::TimedOut => f.write_str("host read timed out"),
            Self::AuthorizationCancelled => f.write_str("authorization cancelled"),
            Self::AuthorizationDenied => f.write_str("authorization denied or unavailable"),
            Self::LockBusy => {
                f.write_str("APT is busy; wait for the native manager, never remove lock files")
            }
            Self::Interrupted => {
                f.write_str("APT was interrupted; inspect native package state before retrying")
            }
            Self::Failed(result) => write!(f, "the package manager {}", result.outcome()),
        }
    }
}
impl std::error::Error for ExecutionError {}
impl From<io::Error> for ExecutionError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

// Tests grow the stdout pipe they already own. This user namespace refuses
// to grow a pipe that belongs to another process. rustix exposes the call
// only on Linux.
#[cfg(test)]
#[cfg(target_os = "linux")]
thread_local! {
    static GROW_STDOUT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Make reads from `pipe` return at once when `on`, or wait for bytes again.
pub(crate) fn set_nonblocking(pipe: &impl AsFd, on: bool) -> io::Result<()> {
    let mut flags = rustix::fs::fcntl_getfl(pipe)?;
    flags.set(rustix::fs::OFlags::NONBLOCK, on);
    Ok(rustix::fs::fcntl_setfl(pipe, flags)?)
}

/// Fails a test whose pipe still waits for bytes, instead of hanging it on
/// a command that prints nothing until it is stopped.
#[cfg(test)]
pub(crate) fn check_nonblocking(pipe: &impl AsFd) -> io::Result<()> {
    if !rustix::fs::fcntl_getfl(pipe)?.contains(rustix::fs::OFlags::NONBLOCK) {
        return Err(io::Error::other(
            "a test command's pipe still waits for bytes",
        ));
    }
    Ok(())
}

fn drain(
    pipe: &mut impl Read,
    output: &mut Vec<u8>,
    limit: usize,
    truncated: &mut bool,
) -> io::Result<bool> {
    let mut buffer = [0; 4096];
    // Bound work per tick even if a child continuously produces output.
    for _ in 0..32 {
        match pipe.read(&mut buffer) {
            Ok(0) => return Ok(false),
            Ok(n) => {
                let keep = n.min(limit.saturating_sub(output.len()));
                output.extend_from_slice(&buffer[..keep]);
                *truncated |= keep < n;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    // There may be more.
    Ok(true)
}

fn drain_output(
    stdout: &mut impl Read,
    stderr: &mut impl Read,
    result: &mut Completion,
    limit: usize,
) -> io::Result<bool> {
    let out = drain(stdout, &mut result.stdout, limit, &mut result.truncated)?;
    let err = drain(stderr, &mut result.stderr, limit, &mut result.truncated)?;
    // When a stream is exactly full, one more tick may prove that it was
    // truncated. Once that's known, only keep draining to fill the other stream.
    let needs_more = |pending, kept| pending && (kept < limit || !result.truncated);
    Ok(needs_more(out, result.stdout.len()) || needs_more(err, result.stderr.len()))
}

pub(crate) fn run(
    command: impl Into<Launch>,
    limits: Limits,
    cancel: &Cancellation,
    write: bool,
) -> Result<Completion, ExecutionError> {
    run_observed(command, limits, cancel, write, &mut |line| {
        cancel.observe(line)
    })
}

/// Like [`run`], and hands each complete line of standard output to
/// `on_line` as soon as it arrives, so a long command can be followed
/// (which package Homebrew is upgrading now, for one).
pub(crate) fn run_observed(
    command: impl Into<Launch>,
    limits: Limits,
    cancel: &Cancellation,
    write: bool,
    on_line: &mut dyn FnMut(&str),
) -> Result<Completion, ExecutionError> {
    if cancel.requested() {
        return Err(ExecutionError::Cancelled);
    }
    let mut command = command.into();
    let program = command.program().to_string_lossy().into_owned();
    command
        .stdin(Io::Null)
        .stdout(Io::Piped)
        .stderr(Io::Piped)
        .process_group();
    if !write {
        command.retry_lost_start();
    }
    let mut child = start_written(|| command.spawn())
        .map_err(|error| ExecutionError::Io(format!("spawn {program}: {error}")))?;
    let mut stdout = child.stdout.take().expect("stdout was piped");
    let mut stderr = child.stderr.take().expect("stderr was piped");
    let start = Instant::now();
    let mut result = Completion {
        code: None,
        signal: None,
        stdout: vec![],
        stderr: vec![],
        truncated: false,
        cancellation_deferred: false,
    };
    let mut reaped = false;
    // Standard output up to here was already handed out line by line.
    let mut reported = 0;
    let mut report = |output: &[u8], last: bool| {
        let mut pending = &output[reported..];
        while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
            let (line, rest) = pending.split_at(end);
            on_line(&String::from_utf8_lossy(line));
            pending = &rest[1..];
        }
        reported = output.len() - pending.len();
        if last && !pending.is_empty() {
            on_line(&String::from_utf8_lossy(pending));
        }
    };
    let supervise = (|| {
        #[cfg(test)]
        #[cfg(target_os = "linux")]
        if let Some(size) = GROW_STDOUT.with(|cell| cell.get()) {
            rustix::pipe::fcntl_setpipe_size(&stdout, size).map_err(io::Error::from)?;
        }
        set_nonblocking(&stdout, true)?;
        set_nonblocking(&stderr, true)?;
        #[cfg(test)]
        {
            check_nonblocking(&stdout)?;
            check_nonblocking(&stderr)?;
        }
        loop {
            drain_output(&mut stdout, &mut stderr, &mut result, limits.output_bytes)?;
            report(&result.stdout, false);
            #[cfg(test)]
            #[cfg(target_os = "linux")]
            let status = child.checked_try_wait()?;
            #[cfg(not(all(test, target_os = "linux")))]
            let status = child.try_wait()?;
            if let Some(status) = status {
                reaped = true;
                // A program that grew its pipe (uutils does) can leave far
                // more behind than one tick reads.
                #[cfg(test)]
                let mut ticks = 0;
                while drain_output(&mut stdout, &mut stderr, &mut result, limits.output_bytes)? {
                    #[cfg(test)]
                    check_drain_ticks(&mut ticks)?;
                }
                report(&result.stdout, true);
                result.code = status.code();
                result.signal = status.signal();
                result.cancellation_deferred = write && cancel.requested();
                return Ok(result);
            }
            #[cfg(test)]
            check_test_deadline(start)?;
            if !write {
                if cancel.requested() {
                    return Err(ExecutionError::Cancelled);
                }
                if start.elapsed() >= limits.timeout {
                    return Err(ExecutionError::TimedOut);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    })();
    // Only an error ends supervision before the child is reaped. The caller
    // gets its answer now; the group is killed and reaped beside it, so a
    // stop never keeps the app busy.
    if !reaped {
        let _ = child.signal_group(rustix::process::Signal::TERM);
        std::thread::spawn(move || stop_group(&mut child, stdout, stderr, STOP_GRACE));
    }
    supervise
}

/// How long a stopped command gets to exit before it is killed.
const STOP_GRACE: Duration = Duration::from_millis(500);

/// Start a program with `spawn`. One written just before it runs can
/// briefly report "text file busy" while another thread's fork still holds
/// its write descriptor. Nothing ran yet, so trying again is safe, even for
/// writes.
pub(crate) fn start_written<T>(mut spawn: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..BUSY_RETRIES {
        match spawn() {
            Err(error) if error.kind() == io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(Duration::from_millis(5));
            }
            result => return result,
        }
    }
    spawn()
}

/// How many times [`start_written`] tries again while a program is busy.
const BUSY_RETRIES: usize = 20;

/// How long a command may run in a test. A fixture that never ends, or
/// never reports its end, then fails its test instead of hanging it. It is
/// well past the longest wait a test means to make (11 seconds, to outlast
/// the default read timeout).
#[cfg(any(test, target_os = "linux"))]
pub(crate) const TEST_COMMAND_LIMIT: Duration = Duration::from_secs(20);

/// Fails a test whose command still runs after [`TEST_COMMAND_LIMIT`].
#[cfg(test)]
fn check_test_deadline(started: Instant) -> io::Result<()> {
    if started.elapsed() >= TEST_COMMAND_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "a test command never reported an exit",
        ));
    }
    Ok(())
}

/// Fails a test whose finished command never stops handing out output,
/// instead of hanging it. No test prints anywhere near this many ticks.
#[cfg(test)]
fn check_drain_ticks(ticks: &mut usize) -> io::Result<()> {
    *ticks += 1;
    if *ticks > 1000 {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "a finished test command kept handing out output",
        ));
    }
    Ok(())
}

/// Finishes stopping a child's process group that was sent SIGTERM: SIGKILL
/// after `grace`, so a program gets to clean up first. In the Flatpak the
/// group is on the host, and both signals go there through the portal.
///
/// Its output keeps being read and dropped until it exits: a command that
/// prints while it stops would otherwise die from a broken pipe, which is
/// how grok crashed.
fn stop_group(child: &mut Child, mut stdout: impl Read, mut stderr: impl Read, grace: Duration) {
    // The child is not reaped until the end, so its process-group ID
    // cannot be reused while it is signalled.
    let mut drop_output = || {
        let _ = drain(&mut stdout, &mut Vec::new(), 0, &mut false);
        let _ = drain(&mut stderr, &mut Vec::new(), 0, &mut false);
    };
    let deadline = Instant::now() + grace;
    while !child.ended() && Instant::now() < deadline {
        drop_output();
        std::thread::sleep(Duration::from_millis(5));
    }
    // Whatever else is left in the group, such as a child that ignored
    // SIGTERM or the leader's own children.
    let _ = child.signal_group(rustix::process::Signal::KILL);
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    #[test]
    fn system_error_codes_are_dropped_and_nothing_else() {
        for (raw, plain) in [
            ("Permission denied (os error 13)", "Permission denied"),
            ("a (os error 2) and b (os error 5)", "a and b"),
            ("é (os error 2) ü", "é ü"),
            // Only a number in the brackets is a code.
            ("kept (os error x)", "kept (os error x)"),
            ("kept (os error 7", "kept (os error 7"),
            ("kept (os error )", "kept (os error )"),
            (" (os error  (os error 5)", " (os error "),
        ] {
            assert_eq!(without_os_code(raw), plain);
        }
    }
    fn failed(code: Option<i32>, signal: Option<i32>, stderr: &str) -> Completion {
        Completion {
            code,
            signal,
            stdout: vec![],
            stderr: stderr.as_bytes().to_vec(),
            truncated: false,
            cancellation_deferred: false,
        }
    }
    struct Scripted(Vec<io::Result<&'static [u8]>>);
    impl Read for Scripted {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let bytes = self.0.remove(0)?;
            buffer[..bytes.len()].copy_from_slice(bytes);
            Ok(bytes.len())
        }
    }
    #[test]
    fn draining_retries_interrupts_caps_output_and_reports_read_errors() {
        let mut output = vec![];
        let mut truncated = false;
        let mut pipe = Scripted(vec![
            Err(io::ErrorKind::Interrupted.into()),
            Ok(b"abc"),
            Ok(b"def"),
            Err(io::ErrorKind::WouldBlock.into()),
        ]);
        assert!(!drain(&mut pipe, &mut output, 4, &mut truncated).unwrap());
        assert_eq!(output, b"abcd");
        assert!(truncated);
        let mut broken = Scripted(vec![Err(io::ErrorKind::BrokenPipe.into())]);
        assert_eq!(
            drain(&mut broken, &mut output, 4, &mut truncated)
                .unwrap_err()
                .kind(),
            io::ErrorKind::BrokenPipe
        );
    }
    #[test]
    fn only_a_signal_a_program_raises_itself_is_a_crash() {
        use rustix::process::Signal;
        for signal in [
            Signal::ILL,
            Signal::TRAP,
            Signal::ABORT,
            Signal::BUS,
            Signal::FPE,
            Signal::SEGV,
            Signal::SYS,
        ] {
            assert!(
                failed(None, Some(signal.as_raw()), "").crashed(),
                "{signal:?}"
            );
        }
        // A stop from outside: the user, a shutdown or the OOM killer.
        for signal in [
            Signal::KILL,
            Signal::TERM,
            Signal::INT,
            Signal::HUP,
            Signal::PIPE,
        ] {
            assert!(
                !failed(None, Some(signal.as_raw()), "").crashed(),
                "{signal:?}"
            );
        }
        assert!(!failed(Some(1), None, "").crashed());
        assert!(!failed(None, None, "").crashed());
    }
    #[test]
    fn a_stream_with_room_keeps_draining_after_the_other_was_cut() {
        /// One byte a read, without end: far below the limit for many ticks.
        struct Trickle;
        impl Read for Trickle {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                buffer[0] = b'o';
                Ok(1)
            }
        }
        let limit = 32 * 4096;
        let mut stdout = Trickle;
        let mut stderr = io::repeat(b'e').take(limit as u64 + 1);
        let mut completion = failed(Some(0), None, "");
        // Standard error is exactly full: one more tick tells if it was cut.
        assert!(drain_output(&mut stdout, &mut stderr, &mut completion, limit).unwrap());
        assert!(!completion.truncated);
        // It was cut and has ended. Standard output still has room.
        assert!(drain_output(&mut stdout, &mut stderr, &mut completion, limit).unwrap());
        assert!(completion.truncated);
        assert_eq!(completion.stdout, vec![b'o'; 64]);
        assert_eq!(completion.stderr, vec![b'e'; limit]);
    }
    #[test]
    fn a_full_stream_known_to_be_cut_asks_for_no_more() {
        // This standard output never ends.
        let mut stdout = io::repeat(b'o');
        let mut stderr = io::empty();
        let mut completion = failed(Some(0), None, "");
        assert!(!drain_output(&mut stdout, &mut stderr, &mut completion, 100).unwrap());
        assert_eq!(completion.stdout, vec![b'o'; 100]);
        assert!(completion.truncated);
    }
    #[test]
    fn a_long_output_is_read_a_bounded_amount_at_a_time() {
        let mut pipe = io::repeat(7).take(200_000);
        let (mut output, mut truncated) = (vec![], false);
        assert!(drain(&mut pipe, &mut output, usize::MAX, &mut truncated).unwrap());
        assert_eq!(output.len(), 32 * 4096);
        assert!(!drain(&mut pipe, &mut output, usize::MAX, &mut truncated).unwrap());
        assert_eq!((output.len(), truncated), (200_000, false));
    }

    #[test]
    fn observed_stdout_keeps_empty_split_and_unterminated_lines_in_order() {
        let observe = |script: &'static str| {
            let (finished, result) = std::sync::mpsc::sync_channel(1);
            let runner = std::thread::spawn(move || {
                let mut command = Command::new("/bin/sh");
                command.args(["-c", script]);
                let mut lines = Vec::new();
                let completion = run_observed(
                    command,
                    Limits::default(),
                    &Cancellation::default(),
                    false,
                    &mut |line| lines.push(line.to_owned()),
                );
                let _ = finished.send((completion, lines));
            });
            let (completion, lines) = result
                .recv_timeout(Duration::from_secs(4))
                .expect("the observer must finish after the fake command exits");
            runner.join().expect("finish the observed fixture");
            let completion = completion.expect("collect the fake command's output");
            assert_eq!(completion.code, Some(0));
            (completion.stdout, lines)
        };
        let (bytes, lines) = observe(
            "printf '\\nalpha\\r\\npartial'; sleep 0.05; printf ' line\\n\\377beta\\nlast'",
        );
        assert_eq!(bytes, b"\nalpha\r\npartial line\n\xffbeta\nlast");
        assert_eq!(lines, ["", "alpha\r", "partial line", "�beta", "last"]);
        let (bytes, lines) = observe("printf 'whole\\n'");
        assert_eq!(bytes, b"whole\n");
        assert_eq!(lines, ["whole"]);
        let (bytes, lines) = observe(":");
        assert!(bytes.is_empty() && lines.is_empty());
    }

    #[test]
    fn a_full_capture_checks_for_a_leftover_byte_on_either_stream() {
        fn capture(stdout_size: usize, stderr_size: usize, limit: usize) -> Completion {
            let mut stdout = io::repeat(b'o').take(stdout_size as u64);
            let mut stderr = io::repeat(b'e').take(stderr_size as u64);
            let mut completion = Completion {
                code: Some(0),
                signal: None,
                stdout: vec![],
                stderr: vec![],
                truncated: false,
                cancellation_deferred: false,
            };
            let ended = (0..4).any(|_| {
                !drain_output(&mut stdout, &mut stderr, &mut completion, limit)
                    .expect("read the exited child's output")
            });
            assert!(
                ended,
                "the capture still asks for data after both streams ended"
            );
            completion
        }

        let limit = 131_072;
        for (stdout, stderr, truncated) in [
            (limit, 0, false),
            (limit + 1, 0, true),
            (0, limit, false),
            (0, limit + 1, true),
            (limit, limit + 1, true),
        ] {
            let completion = capture(stdout, stderr, limit);
            assert_eq!(completion.stdout, vec![b'o'; stdout.min(limit)]);
            assert_eq!(completion.stderr, vec![b'e'; stderr.min(limit)]);
            assert_eq!(completion.truncated, truncated, "{stdout} / {stderr}");
        }
        // A truncated channel must not make the other channel lose useful bytes.
        let limit = 262_144;
        let completion = capture(limit + 1, limit - 1, limit);
        assert_eq!(completion.stdout, vec![b'o'; limit]);
        assert_eq!(completion.stderr, vec![b'e'; limit - 1]);
        assert!(completion.truncated);
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn everything_left_in_a_grown_pipe_is_read_after_the_program_exits() {
        // uutils' head grows its pipe, then writes and exits at once.
        // One read keeps 128 KiB, so 256 KiB still leaves a second read.
        // A busy machine can refuse that. The bytes must arrive either way.
        struct ClearGrow;
        impl Drop for ClearGrow {
            fn drop(&mut self) {
                GROW_STDOUT.with(|cell| cell.set(None));
            }
        }
        let _clear = ClearGrow;
        let limits = Limits {
            output_bytes: 1 << 20,
            ..Limits::default()
        };
        let read_head = |size: Option<usize>| {
            GROW_STDOUT.with(|cell| cell.set(size));
            let mut command = Command::new("/bin/sh");
            command.args(["-c", "exec head -c 900000 /dev/zero"]);
            run(command, limits, &Cancellation::default(), false)
        };
        // No pid file: the shell cleanup's empty path has to run too.
        drop(Shell(
            std::env::temp_dir().join(format!("pkgdeck-no-shell-{}", std::process::id())),
        ));
        let result = grown_or_plain(read_head(Some(1 << 18)), || read_head(None));
        assert_eq!(result.code, Some(0));
        assert_eq!((result.stdout.len(), result.truncated), (900_000, false));
    }
    #[cfg(target_os = "linux")]
    #[rustfmt::skip]
    fn grown_or_plain(grown: Result<Completion, ExecutionError>, plain: impl FnOnce() -> Result<Completion, ExecutionError>) -> Completion {
        if let Err(ExecutionError::Io(message)) = &grown { assert!(message.contains("os error 1"), "{message}"); plain().unwrap() } else { grown.unwrap() }
    }
    #[test]
    fn a_signal_and_an_explicit_stop_reach_every_copy_of_their_job() {
        let request = Cancellation::default();
        let clone = request.clone();
        let different_job = Cancellation::default();
        assert!(!clone.requested());
        request.flag().store(true, Ordering::Relaxed);
        assert!(clone.requested(), "a signal stops the original job");
        assert!(!different_job.requested(), "the other job keeps running");

        let worker = different_job.clone();
        worker.cancel();
        assert!(different_job.requested(), "the worker can stop its caller");
        assert!(different_job.flag().load(Ordering::Relaxed));
    }

    #[test]
    fn setting_a_pipe_nonblocking_changes_the_actual_read_mode() {
        use rustix::fs::{fcntl_getfl, OFlags};

        let (reader, writer) = rustix::pipe::pipe().expect("create the private pipe");
        set_nonblocking(&reader, true).expect("enable nonblocking reads");
        assert!(fcntl_getfl(&reader)
            .expect("read the OS pipe flags")
            .contains(OFlags::NONBLOCK));
        set_nonblocking(&reader, true).expect("leave nonblocking reads enabled");
        assert!(fcntl_getfl(&reader)
            .expect("read the OS pipe flags")
            .contains(OFlags::NONBLOCK));
        let mut byte = [0_u8; 1];
        let error = rustix::io::read(&reader, &mut byte)
            .expect_err("an empty open pipe must return immediately");
        assert_eq!(error, rustix::io::Errno::AGAIN);
        set_nonblocking(&reader, false).expect("restore blocking reads");
        assert!(!fcntl_getfl(&reader)
            .expect("read the restored pipe flags")
            .contains(OFlags::NONBLOCK));
        rustix::io::write(&writer, b"x").expect("write to the private pipe");
        assert_eq!(rustix::io::read(&reader, &mut byte), Ok(1));
        assert_eq!(byte, *b"x");
        // The check that fails a test command fast reads the same flag.
        assert!(check_nonblocking(&reader).is_err());
        set_nonblocking(&reader, true).expect("enable nonblocking reads again");
        check_nonblocking(&reader).expect("the pipe no longer waits");
    }

    #[test]
    fn failures_read_as_one_plain_sentence() {
        let rustup = "error: rustup could not choose a version of cargo to run\nhelp: run 'rustup default stable'\n";
        assert_eq!(
            ExecutionError::Failed(failed(Some(1), None, rustup)).to_string(),
            "the package manager exited with code 1: error: rustup could not choose a version of cargo to run"
        );
        assert_eq!(
            ExecutionError::Helper("authorization runner closed unexpectedly".into()).to_string(),
            "PkgDeck's system helper failed: authorization runner closed unexpectedly"
        );
        assert_eq!(
            ExecutionError::Unreachable("opening http://mirror: Connection refused".into())
                .to_string(),
            "a repository couldn't be reached: opening http://mirror: Connection refused"
        );
        let apt = "WARNING: apt does not have a stable CLI interface.\n\nE: Unable to locate package x\nE: second\n";
        assert_eq!(
            failure_summary(apt.as_bytes()).unwrap(),
            "E: Unable to locate package x"
        );
        assert_eq!(
            failure_summary(b"warning: odd\nsomething broke\n").unwrap(),
            "something broke"
        );
        assert_eq!(
            failure_summary(b"warning: only\n").unwrap(),
            "warning: only"
        );
        let nix = "error:\n       … while calling the 'throw' builtin\n       error: Nixpkgs 26.11 has dropped support for x86_64-darwin.\n";
        assert_eq!(
            failure_summary(nix.as_bytes()).unwrap(),
            "error: Nixpkgs 26.11 has dropped support for x86_64-darwin."
        );
        // A bare marker alone is still better than nothing.
        assert_eq!(failure_summary(b"error:\n").unwrap(), "error:");
        assert_eq!(failure_summary(b"\n  \n"), None);
        assert_eq!(failure_summary(b"bad\x1b[31m").unwrap(), "bad [31m");
        let long = "x".repeat(400);
        assert_eq!(
            failure_summary(long.as_bytes()).unwrap().chars().count(),
            301
        );
        let exact = "日".repeat(300);
        assert_eq!(failure_summary(exact.as_bytes()), Some(exact.clone()));
        let too_long = format!("{exact}月");
        assert_eq!(
            failure_summary(too_long.as_bytes()),
            Some(format!("{exact}…"))
        );
        assert_eq!(failed(Some(2), None, "").outcome(), "exited with code 2");
        assert_eq!(
            failed(None, Some(9), "").outcome(),
            "was stopped by signal 9"
        );
        assert_eq!(failed(None, None, "").outcome(), "was stopped");
    }
    /// Waits up to `limit` for `done`, and says whether it happened. It always
    /// sleeps once first, so no line depends on how fast the runner is.
    fn wait_for(limit: Duration, done: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            std::thread::sleep(Duration::from_millis(5));
            if done() || Instant::now() >= deadline {
                return done();
            }
        }
    }

    /// What a test shell does until it is stopped: it ends by itself after
    /// about a minute, so one whose test was killed (a mutant that made it
    /// hang) cannot go on forking `sleep` forever. A weekly mutation run
    /// once lost its runner to a dozen of those.
    const LINGER: &str = "n=0; while [ $n -lt 3000 ]; do sleep 0.01; n=$((n+1)); done";

    /// The folder of marker files for a shell a test starts. When the test
    /// ends, even on a failed assertion, it kills the shell's process group
    /// (its id is in `pid`, if the shell wrote it) and deletes the folder.
    struct Shell(std::path::PathBuf);

    impl Drop for Shell {
        fn drop(&mut self) {
            let pid = std::fs::read_to_string(self.0.join("pid")).ok();
            let pid = pid.and_then(|pid| pid.trim().parse().ok());
            if let Some(pid) = pid.and_then(rustix::process::Pid::from_raw) {
                let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
            }
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A read stopped once it's ready, in a fresh folder for its marker
    /// files, and how long it took to answer after the stop.
    fn stopped_read(name: &str, script: &str) -> (Shell, Duration) {
        let dir = std::env::temp_dir().join(format!("pkgdeck-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ready = dir.join("ready");
        let shell = Shell(dir.clone());
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script, "sh"]).arg(&dir);
        let thread = std::thread::spawn(move || {
            let cancel = Cancellation::default();
            let stopper = cancel.clone();
            // Timed from the stop: a slow runner may take long to start the shell.
            let watcher = std::thread::spawn(move || {
                wait_for(Duration::from_secs(10), || ready.exists());
                stopper.cancel();
                Instant::now()
            });
            let result = run(command, Limits::default(), &cancel, false);
            let stopped = watcher.join().unwrap();
            (result, stopped.elapsed())
        });
        let (result, elapsed) = thread.join().unwrap();
        assert_eq!(result, Err(ExecutionError::Cancelled));
        (shell, elapsed)
    }

    #[test]
    fn a_stopped_read_is_asked_to_exit_before_it_is_killed() {
        // A program gets the chance to clean up before it is killed.
        let (shell, _) = stopped_read(
            "terminated",
            // It prints while stopping, as grok did: a closed pipe would
            // kill it before it gets to its marker.
            &format!(
                "trap 'echo stopping; echo stopping >&2; : > \"$1/terminated\"; exit 0' TERM; \
                 echo $$ > \"$1/pid\"; : > \"$1/ready\"; {LINGER}"
            ),
        );
        // The trap runs beside the answer. Its marker can only appear if it
        // ran before the SIGKILL that follows the grace.
        assert!(wait_for(Duration::from_secs(5), || shell
            .0
            .join("terminated")
            .exists()));
    }

    #[test]
    fn a_stopped_read_that_ignores_sigterm_is_still_killed() {
        let (shell, elapsed) = stopped_read(
            "ignores-term",
            &format!("trap '' TERM; echo $$ > \"$1/pid\"; : > \"$1/ready\"; {LINGER}"),
        );
        // The read answers at once; the kill follows after the grace.
        assert!(elapsed < STOP_GRACE, "{elapsed:?}");
        let pid = std::fs::read_to_string(shell.0.join("pid")).unwrap();
        let pid = rustix::process::Pid::from_raw(pid.trim().parse().unwrap()).unwrap();
        // Signal 0 only asks whether it is still there; macOS has no /proc.
        let alive = || rustix::process::test_kill_process(pid).is_ok();
        assert!(alive());
        assert!(wait_for(Duration::from_secs(5), || !alive()));
    }

    #[test]
    fn writes_defer_cancellation_and_timeout_until_native_completion() {
        let cancel = Cancellation::default();
        let other = cancel.clone();
        // Handshake with the child: it reports that it started, then waits for
        // the flag. Cancellation therefore always lands while the write runs,
        // however a loaded runner schedules either thread.
        let dir = std::env::temp_dir().join(format!("pkgdeck-deferred-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (ready, flag) = (dir.join("ready"), dir.join("cancelled"));
        let (started, marker) = (ready.clone(), flag.clone());
        let thread = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !started.exists() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            other.cancel();
            std::fs::write(marker, b"").unwrap();
        });
        let mut command = Command::new("/bin/sh");
        command
            .args([
                "-c",
                ": > \"$1\"; while [ ! -e \"$2\" ]; do sleep 0.01; done; printf 'committed\n'",
                "sh",
            ])
            .arg(&ready)
            .arg(&flag);
        let result = run(
            command,
            Limits {
                timeout: Duration::ZERO,
                ..Limits::default()
            },
            &cancel,
            true,
        )
        .unwrap();
        thread.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(result.code, Some(0));
        assert_eq!(result.stdout, b"committed\n");
        assert!(result.cancellation_deferred);
    }
    #[test]
    fn a_write_that_nobody_stopped_defers_no_cancellation() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "printf done"]);
        let result = run(command, Limits::default(), &Cancellation::default(), true).unwrap();
        assert_eq!((result.code, result.stdout), (Some(0), b"done".to_vec()));
        assert!(!result.cancellation_deferred);
    }
    #[test]
    fn a_busy_program_is_tried_twenty_more_times_and_other_errors_end_at_once() {
        use io::ErrorKind::{ExecutableFileBusy, NotFound};
        // Each try gets its number; the answer decides what that try returns.
        let tries = |answer: fn(usize) -> io::Result<usize>| {
            let mut tries = 0;
            let result = start_written(|| {
                tries += 1;
                answer(tries)
            });
            (result.map_err(|error| error.kind()), tries)
        };
        let busy_until = |n| {
            if n < 3 {
                Err(ExecutableFileBusy.into())
            } else {
                Ok(n)
            }
        };
        assert_eq!(tries(busy_until), (Ok(3), 3));
        assert_eq!(
            tries(|_| Err(ExecutableFileBusy.into())),
            (Err(ExecutableFileBusy), 21)
        );
        assert_eq!(tries(|_| Err(NotFound.into())), (Err(NotFound), 1));
    }
    #[test]
    fn a_test_command_past_its_deadline_fails_its_test() {
        let expired = Instant::now()
            .checked_sub(TEST_COMMAND_LIMIT)
            .expect("the clock has run longer than the limit");
        let error = check_test_deadline(expired).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        check_test_deadline(Instant::now()).unwrap();
    }
    #[test]
    fn a_test_command_that_never_stops_draining_fails_its_test() {
        let mut ticks = 0;
        for _ in 0..1000 {
            check_drain_ticks(&mut ticks).unwrap();
        }
        let error = check_drain_ticks(&mut ticks).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
    #[test]
    fn output_lines_arrive_while_the_program_runs() {
        // The program goes on only after its first line was seen here.
        let marker = std::env::temp_dir().join(format!("pkgdeck-seen-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "printf 'first\\n'; tries=0
            until [ -e \"$0\" ]; do
                tries=$((tries + 1)); [ $tries -lt 1000 ] || exit 1; sleep 0.01
            done
            printf 'second\\nlast'",
        ]);
        command.arg(&marker);
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = lines.clone();
        let mark = marker.clone();
        let cancel = Cancellation::default().with_output(Arc::new(move |line: &str| {
            seen.lock().unwrap().push(line.to_owned());
            std::fs::write(&mark, "").unwrap();
        }));
        assert!(format!("{cancel:?}").contains("observed: true"));
        let result = run(command, Limits::default(), &cancel, false).unwrap();
        std::fs::remove_file(&marker).unwrap();
        assert_eq!(result.stdout, b"first\nsecond\nlast");
        assert_eq!(*lines.lock().unwrap(), ["first", "second", "last"]);
    }
    #[test]
    fn a_program_still_open_for_writing_runs_once_it_is_closed() {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("pkgdeck-busy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tool");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(b"#!/bin/sh\nprintf ran\n").unwrap();
        file.set_permissions(std::fs::Permissions::from_mode(0o755))
            .unwrap();
        // The open write descriptor makes exec fail with "text file busy"
        // until it closes.
        let holder = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            drop(file);
        });
        let result = run(
            Command::new(&path),
            Limits::default(),
            &Cancellation::default(),
            false,
        )
        .unwrap();
        holder.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(result.code, Some(0));
        assert_eq!(result.stdout, b"ran");
    }
}
