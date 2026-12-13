//! Run the CLI against a real pseudo-terminal on macOS and Linux.
use rustix::{
    fs::{fcntl_setfl, open, Mode, OFlags},
    io::{fcntl_setfd, FdFlags},
    process::{kill_process_group, Pid, Signal},
    pty::{grantpt, openpt, ptsname, unlockpt, OpenptFlags},
};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, Command, Output},
    thread,
    time::{Duration, Instant},
};

pub fn command(invocation: &str) -> Command {
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(invocation);
    command
}

pub fn run(home: &Path, command: Command, answer: &str) -> Output {
    run_with_limit(home, command, answer, Duration::from_secs(15))
        .expect("run pkd in a pseudo-terminal")
}

pub fn run_with_limit(
    home: &Path,
    mut command: Command,
    answer: &str,
    limit: Duration,
) -> io::Result<Output> {
    // Own the terminal directly. A command launched through script runs
    // in another session and can survive the death of its wrapper.
    let terminal = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
    fcntl_setfd(&terminal, FdFlags::CLOEXEC)?;
    grantpt(&terminal)?;
    unlockpt(&terminal)?;
    let peer = File::from(open(
        ptsname(&terminal, Vec::new())?,
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    fcntl_setfl(&terminal, OFlags::NONBLOCK)?;
    let mut child = command
        .env("PKGDECK_TEST_CLI", env!("CARGO_BIN_EXE_pkd"))
        .env("SHELL", "/bin/sh")
        .env("TERM", "xterm-256color")
        .env("PATH", home)
        .env("HOME", home)
        .env_remove("SNAP")
        .env_remove("FLATPAK_ID")
        .stdin(peer.try_clone()?)
        .stdout(peer.try_clone()?)
        .stderr(peer.try_clone()?)
        .process_group(0)
        .spawn()?;
    // Keep both ends open through the wait. Closing the peer can discard
    // unread output. Closing the terminal can race the timeout with a hangup.
    let mut terminal = File::from(terminal);
    let output = communicate(&mut child, &mut terminal, answer, limit);
    if output.is_err() && child.try_wait()?.is_none() {
        kill_process_group(Pid::from_child(&child), Signal::KILL)?;
        child.wait()?;
    }
    output
}

fn communicate(
    child: &mut Child,
    terminal: &mut File,
    answer: &str,
    limit: Duration,
) -> io::Result<Output> {
    let start = Instant::now();
    terminal.write_all(answer.as_bytes())?;
    let mut stdout = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let status = child.try_wait()?;
        let n = match terminal.read(&mut buffer) {
            Ok(n) => n,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => 0,
            Err(error) => return Err(error),
        };
        if n == 0 {
            if let Some(status) = status {
                return Ok(Output {
                    status,
                    stdout,
                    stderr: Vec::new(),
                });
            }
            thread::sleep(Duration::from_millis(10));
        } else {
            stdout.extend_from_slice(&buffer[..n]);
        }
        if start.elapsed() >= limit {
            return Err(io::ErrorKind::TimedOut.into());
        }
    }
}
