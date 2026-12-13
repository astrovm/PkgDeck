//! A real pseudo-terminal with the same deadline on macOS and Linux.
use rustix::process::{kill_process_group, Pid, Signal};
use std::{
    fs::{self, File},
    io::{self, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

pub fn command(invocation: &str) -> Command {
    let mut command = Command::new("/usr/bin/script");
    if cfg!(target_os = "macos") {
        command.args(["-q", "/dev/null", "/bin/sh", "-c", invocation]);
    } else {
        command.args(["-qec", invocation, "/dev/null"]);
    }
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
    // Capture to the fixture directory so a full pipe cannot stall script
    // while we wait for it to finish.
    let stdout = home.join("terminal.stdout");
    let stderr = home.join("terminal.stderr");
    let mut child = command
        .env("PKGDECK_TEST_CLI", env!("CARGO_BIN_EXE_pkd"))
        .env("SHELL", "/bin/sh")
        .env("TERM", "xterm-256color")
        .env("PATH", home)
        .env("HOME", home)
        .env_remove("SNAP")
        .env_remove("FLATPAK_ID")
        .stdin(Stdio::piped())
        .stdout(File::create(&stdout)?)
        .stderr(File::create(&stderr)?)
        .process_group(0)
        .spawn()?;
    // Apple's script can send EOF before the buffered answer. Keep the
    // pipe open until the command exits so approval cannot become Ctrl-D.
    let mut input = child.stdin.take().expect("piped terminal input");
    // Reap script even if it exits before reading the answer.
    let sent = input.write_all(answer.as_bytes());
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= limit {
            kill_process_group(Pid::from_child(&child), Signal::KILL)?;
            child.wait()?;
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(10));
    };
    sent?;
    Ok(Output {
        status,
        stdout: fs::read(stdout)?,
        stderr: fs::read(stderr)?,
    })
}
