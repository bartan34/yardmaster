//! How the app ends, and a short local record of it.
//!
//! A menu-bar app has no window to keep it alive and, launched from Finder or `open`,
//! no terminal for its stderr, so an unexpected quit left no trace. This module decides
//! when an exit request is honoured (only an explicit Quit, never "the last window
//! closed") and appends one line per launch, main-window open and close, exit, and
//! panic to `data_dir()/logs/app.log` (rotated at 128 KiB to `app.log.1`). The file
//! stays on this machine; no line carries a path inside a project, a setting, or a
//! panic message (only its source location), so nothing a scan found can reach it.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::poller::now_ms;

/// Log file name inside `data_dir()/logs`.
const FILE: &str = "app.log";
/// Size past which the log is moved to `app.log.1` before the next line.
const MAX_BYTES: u64 = 128 * 1024;

/// Set when Yardmaster itself asked to exit (Quit in the tray menu or the popover).
static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Whether the app should keep running after an exit request. Tauri asks with
/// `code: None` when the last window was destroyed: a menu-bar app lives on in the
/// tray, so that request is refused. `app.exit(code)` (Quit) asks with `Some(code)` and
/// is honoured.
#[must_use]
pub fn keep_running(code: Option<i32>) -> bool {
    code.is_none()
}

/// Note an exit request from the run loop; returns whether to prevent it.
pub fn on_exit_requested(code: Option<i32>) -> bool {
    let keep = keep_running(code);
    if keep {
        record(&format!(
            "exit requested because no window is left; staying in the {}",
            tray_area()
        ));
    } else {
        EXIT_REQUESTED.store(true, Ordering::Relaxed);
        record(&format!(
            "quit requested (code {})",
            code.unwrap_or_default()
        ));
    }
    keep
}

/// Where the app keeps living with no window: the menu bar on macOS, the system tray
/// (notification area) elsewhere.
const fn tray_area() -> &'static str {
    if cfg!(target_os = "macos") {
        "menu bar"
    } else {
        "system tray"
    }
}

/// Note the end of the run loop.
pub fn on_exit() {
    record(exit_note(EXIT_REQUESTED.load(Ordering::Relaxed)));
}

/// The log line for the end of the run loop. Without a request of our own the system
/// ended the app: on macOS that is AppKit's `terminate:` (⌘Q in the app menu while the
/// main window is open, Quit in the Dock, logout, or a quit Apple Event). A kill signal
/// (SIGKILL, or a privacy kill by `tccd`) never reaches this point, so a log that stops
/// without an `exit` line means the process was killed.
#[must_use]
pub fn exit_note(requested: bool) -> &'static str {
    if requested {
        "exit: Quit"
    } else if cfg!(target_os = "macos") {
        "exit: ended by the system (app menu ⌘Q, Dock Quit, logout, or a quit Apple Event), not by Yardmaster's Quit"
    } else {
        "exit: ended by the system (a session logoff, shutdown, or an end-task request), not by Yardmaster's Quit"
    }
}

/// Install the panic hook and note the launch with the build it runs. Returns whether
/// this is the app's first launch on this machine.
pub fn on_start() -> bool {
    let path = log_path();
    let first = path.as_deref().is_some_and(never_logged);
    install_panic_hook();
    record(&format!(
        "start {} ({})",
        env!("CARGO_PKG_VERSION"),
        env!("YARDMASTER_GIT_HASH")
    ));
    // A log that cannot be written would make every launch look like the first.
    first && path.is_some_and(|p| p.exists())
}

/// Whether no launch was ever logged at `path`: every launch writes a line, so neither
/// the log nor its rotated copy exists only before the first one.
fn never_logged(path: &Path) -> bool {
    !path.exists() && !path.with_extension("log.1").exists()
}

/// Log a panic's thread and source location (never its message, which may hold data)
/// before the default hook prints it.
pub fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = info.location().map_or_else(
            || "an unknown place".to_owned(),
            |l| format!("{}:{}", l.file(), l.line()),
        );
        let current = std::thread::current();
        let thread = current.name().unwrap_or("unnamed");
        record(&format!("panic in thread {thread} at {place}"));
        default(info);
    }));
}

/// Where the log lives, when a data directory is known.
#[must_use]
pub fn log_path() -> Option<PathBuf> {
    yardmaster_core::config::data_dir().map(|d| d.join("logs").join(FILE))
}

/// Append one event to the log. Failures are ignored: the log must never stop the app.
pub fn record(event: &str) {
    if let Some(path) = log_path() {
        let _ = append(&path, &line(now_ms(), std::process::id(), event));
    }
}

/// `2026-11-19 15:48:02 pid 4242 <event>` plus a newline; the event is kept on one line.
fn line(now_ms: u64, pid: u32, event: &str) -> String {
    let when = yardmaster_agents::usage::local_format(now_ms, "%Y-%m-%d %H:%M:%S");
    let event = event.replace(['\n', '\r'], " ");
    format!("{when} pid {pid} {event}\n")
}

/// Whether a log of `len` bytes is moved aside before the next line.
fn should_rotate(len: u64) -> bool {
    len >= MAX_BYTES
}

/// Serialises log rotation and appends across threads.
static LOG_LOCK: Mutex<()> = Mutex::new(());

fn append(path: &Path, line: &str) -> std::io::Result<()> {
    let _guard = LOG_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    if fs::metadata(path).is_ok_and(|m| should_rotate(m.len())) {
        fs::rename(path, path.with_extension("log.1"))?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_explicit_quit_ends_the_app() {
        assert!(keep_running(None), "last window closed: stay in the tray");
        assert!(!keep_running(Some(0)));
        assert!(!keep_running(Some(1)));
    }

    #[test]
    fn exit_note_tells_quit_from_system_termination() {
        assert_eq!(exit_note(true), "exit: Quit");
        assert!(exit_note(false).contains("ended by the system"));
    }

    #[test]
    fn line_is_one_line_with_pid() {
        let l = line(0, 42, "a\nb\rc");
        assert!(l.ends_with(" pid 42 a b c\n"), "{l}");
        assert_eq!(l.matches('\n').count(), 1);
    }

    #[test]
    fn rotates_at_the_cap() {
        assert!(!should_rotate(0));
        assert!(!should_rotate(MAX_BYTES - 1));
        assert!(should_rotate(MAX_BYTES));
    }

    #[test]
    fn append_creates_the_folder_and_rotates() {
        let dir = std::env::temp_dir().join(format!(
            "yardmaster-lifecycle-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let path = dir.join("logs").join(FILE);
        assert!(never_logged(&path), "first launch");
        append(&path, "one\n").unwrap();
        assert!(!never_logged(&path), "every later launch");
        append(&path, "two\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "one\ntwo\n");

        fs::write(&path, vec![b'x'; usize::try_from(MAX_BYTES).unwrap()]).unwrap();
        append(&path, "three\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "three\n");
        assert_eq!(
            fs::metadata(path.with_extension("log.1")).unwrap().len(),
            MAX_BYTES
        );
        fs::remove_file(&path).unwrap();
        assert!(!never_logged(&path), "the rotated copy counts too");
        fs::remove_dir_all(&dir).unwrap();
    }
}
