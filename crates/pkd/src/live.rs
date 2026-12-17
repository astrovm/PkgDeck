//! Transient terminal feedback on stderr: a spinner while PkgDeck works and
//! permanent one-line results as changes finish. Stdout stays reserved for
//! the command's result, so pipes and `--json` are unaffected.
use std::io::{self, IsTerminal, Write};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthChar;

const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

#[derive(Default)]
struct State {
    label: Option<String>,
    detail: String,
    since: Option<Instant>,
    /// Columns covered by the spinner line, erased with spaces so no cursor
    /// escape codes are written when color is off.
    drawn: usize,
    /// The spinner frame the animation thread showed last.
    frame: usize,
    stop: bool,
}

pub struct Live {
    /// Redraw a spinner in place; false when stderr is a pipe or a file.
    animated: bool,
    color: bool,
    width: usize,
    state: Arc<Mutex<State>>,
    thread: Option<JoinHandle<()>>,
}

impl Live {
    pub fn new(color: bool) -> Self {
        let animated =
            io::stderr().is_terminal() && std::env::var("TERM").is_ok_and(|term| term != "dumb");
        Self::with_animation(color, animated)
    }
    /// No spinner and no result lines, for `--json`.
    pub fn off() -> Self {
        Self::with_animation(false, false)
    }
    /// A spinner that animates even when stderr is not a terminal.
    #[cfg(test)]
    pub fn forced(color: bool) -> Self {
        Self::with_animation(color, true)
    }
    fn with_animation(color: bool, animated: bool) -> Self {
        let width = rustix::termios::tcgetwinsize(io::stderr())
            .map_or(80, |size| usize::from(size.ws_col))
            .clamp(24, 200);
        let state = Arc::new(Mutex::new(State::default()));
        let thread = animated.then(|| {
            let state = Arc::clone(&state);
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_millis(80));
                let mut state = state.lock().unwrap();
                if state.stop {
                    break;
                }
                // draw shows nothing while there is no status.
                let frame = (state.frame + 1) % FRAMES.len();
                state.frame = frame;
                draw(&mut state, frame, width, color);
            })
        });
        Self {
            animated,
            color,
            width,
            state,
            thread,
        }
    }
    pub fn color(&self) -> bool {
        self.color
    }
    /// True when stderr is a terminal and the spinner is shown.
    pub fn animated(&self) -> bool {
        self.animated
    }
    /// Show what PkgDeck is doing now. Replaces the previous status.
    pub fn status(&self, label: impl Into<String>) {
        if !self.animated {
            return;
        }
        let mut state = self.state.lock().unwrap();
        state.label = Some(label.into());
        state.detail.clear();
        state.since = Some(Instant::now());
        draw(&mut state, 0, self.width, self.color);
    }
    /// A short secondary note next to the status, such as the latest manager output.
    pub fn detail(&self, text: &str) {
        if !self.animated {
            return;
        }
        let line = text.lines().rev().find(|line| !line.trim().is_empty());
        let mut state = self.state.lock().unwrap();
        state.detail = line
            .map(|line| crate::presentation::clean(line.trim()))
            .unwrap_or_default();
    }
    /// The status and its detail, as they show now.
    #[cfg(test)]
    pub fn showing(&self) -> (Option<String>, String) {
        let state = self.state.lock().unwrap();
        (state.label.clone(), state.detail.clone())
    }
    /// Remove the spinner line, for example before a prompt.
    pub fn clear(&self) {
        let mut state = self.state.lock().unwrap();
        state.label = None;
        erase(&mut state);
    }
    /// Print a permanent line above the spinner.
    pub fn line(&self, text: &str) {
        let mut state = self.state.lock().unwrap();
        erase(&mut state);
        let mut err = io::stderr().lock();
        let _ = writeln!(err, "{text}");
        let _ = err.flush();
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        {
            let mut state = self.state.lock().unwrap();
            state.stop = true;
            erase(&mut state);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn erase(state: &mut State) {
    erase_with(state, write_status);
}

fn erase_with(state: &mut State, write: impl FnOnce(std::fmt::Arguments<'_>)) {
    if state.drawn > 0 {
        write(format_args!("\r{}\r", " ".repeat(state.drawn)));
        state.drawn = 0;
    }
}

fn draw(state: &mut State, frame: usize, width: usize, color: bool) {
    draw_with(
        state,
        frame,
        width,
        color,
        |since| since.elapsed().as_secs(),
        write_status,
    );
}

fn draw_with(
    state: &mut State,
    frame: usize,
    width: usize,
    color: bool,
    seconds_since: impl FnOnce(Instant) -> u64,
    write: impl FnOnce(std::fmt::Arguments<'_>),
) {
    let Some(label) = &state.label else {
        return;
    };
    let seconds = state.since.map_or(0, seconds_since);
    let timer = if seconds >= 2 {
        format!(" {seconds}s")
    } else {
        String::new()
    };
    // Keep the line one column short of the edge so the terminal never wraps it.
    let room = width.saturating_sub(3 + timer.len() + 1);
    let label = fit(label, room);
    let detail_room = room.saturating_sub(display_width(&label) + 3);
    let detail = if state.detail.is_empty() || detail_room < 8 {
        String::new()
    } else {
        fit(&state.detail, detail_room)
    };
    let (spin, dim, reset) = if color {
        ("\x1b[36m", "\x1b[2m", "\x1b[0m")
    } else {
        ("", "", "")
    };
    use std::fmt::Write as _;
    let mut line = format!("\r{spin}{}{reset} {label}", FRAMES[frame]);
    let mut columns = 2 + display_width(&label);
    if !detail.is_empty() {
        let _ = write!(line, "{dim}  {detail}{reset}");
        columns += 2 + display_width(&detail);
    }
    if !timer.is_empty() {
        let _ = write!(line, "{dim}{timer}{reset}");
        columns += timer.len();
    }
    line.push_str(&" ".repeat(state.drawn.saturating_sub(columns)));
    write(format_args!("{line}"));
    state.drawn = state.drawn.max(columns);
}

fn write_status(line: std::fmt::Arguments<'_>) {
    let mut err = io::stderr().lock();
    let _ = err.write_fmt(line);
    let _ = err.flush();
}

fn display_width(text: &str) -> usize {
    text.chars().filter_map(UnicodeWidthChar::width).sum()
}

fn fit(text: &str, width: usize) -> String {
    if display_width(text) <= width {
        return text.into();
    }
    let mut output = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        used += w;
        output.push(c);
    }
    output.push('…');
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered(
        state: &mut State,
        frame: usize,
        width: usize,
        color: bool,
        seconds: u64,
    ) -> String {
        let mut text = String::new();
        draw_with(
            state,
            frame,
            width,
            color,
            |_| seconds,
            |line| {
                text = line.to_string();
            },
        );
        text
    }

    #[test]
    fn spinner_leaves_room_before_the_terminal_edge_and_erases_its_longest_line() {
        let mut state = State {
            label: Some("Installing 工具".into()),
            detail: "Downloading package".into(),
            ..State::default()
        };
        assert_eq!(
            rendered(&mut state, 1, 30, false, 0),
            "\r⠙ Installing 工具  Downloa…"
        );
        assert_eq!(state.drawn, 27);
        // There are now fewer than eight columns for the detail.
        assert_eq!(
            rendered(&mut state, 2, 29, false, 0),
            "\r⠹ Installing 工具          "
        );
        assert_eq!(state.drawn, 27);

        let mut erased = String::new();
        erase_with(&mut state, |line| erased = line.to_string());
        assert_eq!(erased, format!("\r{}\r", " ".repeat(27)));
        erase_with(&mut state, |_| panic!("there is no line left to erase"));

        state.label = Some("Installing a package with a long name".into());
        state.detail.clear();
        assert_eq!(
            rendered(&mut state, 3, 24, false, 0),
            "\r⠸ Installing a packag…"
        );
        assert!(state.drawn < 24);
    }

    #[test]
    fn spinner_shows_the_timer_after_two_seconds_and_keeps_terminal_codes_optional() {
        let mut state = State {
            label: Some("Checking".into()),
            since: Some(Instant::now()),
            ..State::default()
        };
        assert_eq!(rendered(&mut state, 0, 24, false, 1), "\r⠋ Checking");
        assert_eq!(
            rendered(&mut state, 0, 24, true, 2),
            "\r\x1b[36m⠋\x1b[0m Checking\x1b[2m 2s\x1b[0m"
        );
        assert_eq!(state.drawn, 13);
        assert_eq!(rendered(&mut state, 1, 24, false, 3), "\r⠙ Checking 3s");
        state.label = Some("Checking 0123456789".into());
        assert_eq!(
            rendered(&mut state, 2, 24, false, 123),
            "\r⠹ Checking 01234… 123s"
        );
        assert_eq!(state.drawn, 22);
    }

    #[test]
    fn dropping_live_feedback_stops_the_spinner_thread() {
        let live = Live::forced(false);
        let state = Arc::clone(&live.state);
        drop(live);
        let stopped = {
            let mut state = state.lock().expect("spinner state");
            let stopped = state.stop;
            // Do not leak a running thread if the destructor failed to stop it.
            state.stop = true;
            stopped
        };
        assert!(stopped);
        assert_eq!(Arc::strong_count(&state), 1);
    }

    #[test]
    fn spinner_draws_status_detail_and_timer_then_clears() {
        for color in [false, true] {
            let live = Live::forced(color);
            assert!(live.animated() && live.color() == color);
            live.status("Installing a package with a long name");
            live.detail("line one\n\nUnpacking tool\n");
            assert_eq!(live.state.lock().unwrap().detail, "Unpacking tool");
            // Wait for the animation thread to draw a frame. A busy test
            // machine can delay it well past one 80 ms tick.
            let start = Instant::now();
            while live.state.lock().unwrap().frame == 0 {
                assert!(start.elapsed() < Duration::from_secs(30));
                std::thread::sleep(Duration::from_millis(5));
            }
            live.line("✓ Install tool");
            let mut state = live.state.lock().unwrap();
            state.since = Some(Instant::now() - Duration::from_secs(3));
            draw(&mut state, 1, 60, color);
            assert!(state.drawn > 0);
            // Too narrow for the detail: only the label is drawn.
            draw(&mut state, 2, 24, color);
            drop(state);
            live.clear();
            assert_eq!(live.state.lock().unwrap().drawn, 0);
        }
        // Nothing to draw without a status.
        let mut idle = State::default();
        draw(&mut idle, 0, 80, true);
        assert_eq!(idle.drawn, 0);
        let quiet = Live::off();
        assert!(!quiet.animated());
        quiet.status("ignored");
        quiet.detail("ignored");
        assert!(quiet.state.lock().unwrap().label.is_none());
    }
    #[test]
    fn fit_truncates_by_display_width() {
        assert_eq!(fit("abc", 5), "abc");
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("工具工具", 5), "工具…");
    }
}
