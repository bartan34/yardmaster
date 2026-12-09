//! Finding and running a vendor's own CLI (`claude`, `codex`, `opencode`).
//!
//! A GUI app inherits a short `PATH` (on macOS `/usr/bin:/bin:/usr/sbin:/sbin`), and
//! shell aliases never apply to a spawned program, so the binary is looked up on
//! `PATH` and then in the folders the vendors' installers use. The child gets the
//! binary's own folder first on its `PATH` (an npm-installed CLI is a `node` script
//! that expects `node` next to it), no stdin, and the environment that points it at
//! the configuration Yardmaster reads. Our own child is ended when it takes longer
//! than [`TIMEOUT`]; no other process is touched.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use yardmaster_core::redact::redact_text;

/// How long a vendor CLI may take.
const TIMEOUT: Duration = Duration::from_secs(60);
/// Characters of output kept for a report.
const MAX_OUTPUT: usize = 600;
/// Most bytes captured from one pipe of a child process.
const MAX_CAPTURE_BYTES: u64 = 4 * 1024 * 1024;

/// One command: the program, its arguments, and the environment changes that point it
/// at the configuration Yardmaster reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Invocation {
    /// The resolved binary.
    pub program: PathBuf,
    /// Its arguments, passed as they are (no shell).
    pub args: Vec<String>,
    /// `(name, Some(value))` sets a variable, `(name, None)` removes it.
    pub env: Vec<(String, Option<PathBuf>)>,
    /// The working folder (the home directory, so no project file is picked up).
    pub cwd: PathBuf,
}

impl Invocation {
    /// The command line as it could be typed in a POSIX shell, environment first.
    pub fn display(&self) -> String {
        let mut words = Vec::new();
        let removed: Vec<&str> = self
            .env
            .iter()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.as_str())
            .collect();
        if !removed.is_empty() {
            words.push("env".to_owned());
            for name in removed {
                words.push("-u".to_owned());
                words.push(name.to_owned());
            }
        }
        for (name, value) in &self.env {
            if let Some(value) = value {
                words.push(format!("{name}={}", quote(&value.to_string_lossy())));
            }
        }
        words.push(quote(&self.program.to_string_lossy()));
        words.extend(self.args.iter().map(|a| quote(a)));
        words.join(" ")
    }

    /// Run it. `Ok` carries the (redacted, shortened) output of a successful run;
    /// `Err` says why it failed.
    pub fn run(&self) -> Result<String, String> {
        self.run_for(TIMEOUT)
    }

    pub(crate) fn run_for(&self, timeout: Duration) -> Result<String, String> {
        let name = self.name();
        let out = self.capture(timeout)?;
        let mut text = out.stdout;
        if !out.stderr.trim().is_empty() {
            if !text.trim().is_empty() {
                text.push('\n');
            }
            text.push_str(&out.stderr);
        }
        let text = tail(&text);
        if out.status.success() {
            Ok(text)
        } else if text.is_empty() {
            Err(format!("{name} failed ({})", out.status))
        } else {
            Err(format!("{name} failed ({}): {text}", out.status))
        }
    }

    /// The program's file name, for messages.
    pub(crate) fn name(&self) -> String {
        self.program.file_name().map_or_else(
            || "the command".to_owned(),
            |n| n.to_string_lossy().into_owned(),
        )
    }

    /// Run it and keep its whole output, unredacted (for output that is parsed, never
    /// shown). Our own child is ended after `timeout`.
    pub(crate) fn capture(&self, timeout: Duration) -> Result<Captured, String> {
        let name = self.name();
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args)
            .current_dir(&self.cwd)
            .env("PATH", child_path(&self.program))
            .env("NO_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in &self.env {
            match value {
                Some(value) => cmd.env(key, value),
                None => cmd.env_remove(key),
            };
        }
        yardmaster_core::no_console_window(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| spawn_error(&name, &self.program, &e))?;
        let stdout = drain(child.stdout.take());
        let stderr = drain(child.stderr.take());
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let grace = Instant::now() + Duration::from_millis(500);
                    let _ = join_by(stdout, grace);
                    let _ = join_by(stderr, grace);
                    return Err(format!(
                        "{name} did not finish within {} s and was stopped",
                        timeout.as_secs()
                    ));
                }
                Err(e) => return Err(format!("{name}: {e}")),
            }
        };
        // A program the child started may still hold the pipes after the child is
        // gone (a daemon it spawned): wait a moment, then go on without that output.
        let until = deadline.min(Instant::now() + DRAIN_GRACE);
        let stdout = join_by(stdout, until);
        let mut stderr = join_by(stderr, until);
        let cut = stdout.is_none() || stderr.is_none();
        let stdout = stdout.unwrap_or_default();
        if cut {
            let text = stderr.get_or_insert_with(String::new);
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(OUTPUT_CUT);
        }
        Ok(Captured {
            status,
            stdout,
            stderr: stderr.unwrap_or_default(),
        })
    }
}

/// How long a finished child's output may take to close.
const DRAIN_GRACE: Duration = Duration::from_secs(2);

/// Appended to stderr when the output was not closed in time.
pub(crate) const OUTPUT_CUT: &str = "(output cut short: a program it started still holds it open)";

/// A drain thread's text, or `None` when it is still reading at `until` (the thread
/// is left to end when the pipe closes).
pub(crate) fn join_by(handle: std::thread::JoinHandle<String>, until: Instant) -> Option<String> {
    while !handle.is_finished() {
        if Instant::now() >= until {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    handle.join().ok()
}

/// What a finished child printed.
pub(crate) struct Captured {
    /// How it ended.
    pub status: std::process::ExitStatus,
    /// Everything on stdout.
    pub stdout: String,
    /// Everything on stderr.
    pub stderr: String,
}

/// Why a vendor CLI could not start. On Windows, Rust refuses to pass some characters
/// to a `.cmd`/`.bat` script (`InvalidInput`), which needs a plainer explanation.
fn spawn_error(name: &str, program: &Path, e: &std::io::Error) -> String {
    let batch = program
        .extension()
        .and_then(|x| x.to_str())
        .is_some_and(|x| x.eq_ignore_ascii_case("cmd") || x.eq_ignore_ascii_case("bat"));
    if batch && e.kind() == std::io::ErrorKind::InvalidInput {
        format!(
            "this command has characters Windows cannot pass to a .cmd script; run it in a terminal instead ({name}: {e})"
        )
    } else {
        format!("cannot run {name}: {e}")
    }
}

/// Read a pipe on its own thread, so a chatty child never blocks on a full pipe or
/// exhausts memory while we wait for it. The first [`MAX_CAPTURE_BYTES`] are kept and the
/// rest is read and thrown away: `take(...).read_to_end` stops *reading* at the cap, which
/// leaves the child blocked on a full pipe and joins forever.
pub(crate) fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let mut chunk = [0u8; 8192];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let room = usize::try_from(MAX_CAPTURE_BYTES)
                            .unwrap_or(usize::MAX)
                            .saturating_sub(bytes.len());
                        if room > 0 {
                            bytes.extend_from_slice(&chunk[..n.min(room)]);
                        }
                    }
                }
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// The binary `name` on `PATH` or in the vendors' usual install folders.
pub(crate) fn find(name: &str, home: &Path) -> Option<PathBuf> {
    let names: Vec<String> = if cfg!(windows) {
        vec![format!("{name}.exe"), format!("{name}.cmd")]
    } else {
        vec![name.to_owned()]
    };
    // Name-major: a native `.exe` anywhere beats a `.cmd` shim.
    let dirs = search_dirs(home);
    names
        .iter()
        .flat_map(|n| dirs.iter().map(move |dir| dir.join(n)))
        .find(|candidate| is_program(candidate))
}

/// `PATH`, then the folders installers put these CLIs in.
fn search_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    dirs.extend(extra_dirs(home));
    dirs.retain(|d| d.is_absolute());
    dirs
}

fn extra_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if cfg!(windows) {
        let roaming = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join("AppData").join("Roaming"));
        dirs.push(roaming.join("npm"));
        dirs.push(home.join("scoop").join("shims"));
    } else {
        dirs.extend(
            ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"]
                .into_iter()
                .map(PathBuf::from),
        );
        dirs.push(home.join(".claude").join("local"));
        dirs.push(home.join(".npm-global").join("bin"));
        dirs.push(home.join(".volta").join("bin"));
    }
    dirs.push(home.join(".local").join("bin"));
    dirs.push(home.join(".opencode").join("bin"));
    dirs.push(home.join(".bun").join("bin"));
    dirs
}

#[cfg(unix)]
pub(crate) fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
pub(crate) fn is_program(path: &Path) -> bool {
    path.is_file()
}

/// The child's `PATH`: the binary's own folder, then ours, then the usual folders.
pub(crate) fn child_path(program: &Path) -> OsString {
    let mut dirs: Vec<PathBuf> = program
        .parent()
        .map(Path::to_path_buf)
        .into_iter()
        .collect();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    if let Some(home) = crate::paths::home() {
        dirs.extend(extra_dirs(&home));
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

/// One word as a POSIX shell would need it.
fn quote(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,~".contains(c));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// The last [`MAX_OUTPUT`] characters of a command's output, redacted and on as few
/// lines as it had.
pub(crate) fn tail(text: &str) -> String {
    let text = redact_text(text.trim());
    let count = text.chars().count();
    if count <= MAX_OUTPUT {
        return text;
    }
    let skip = count - MAX_OUTPUT;
    format!("…{}", text.chars().skip(skip).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_quotes_and_shows_the_environment() {
        let inv = Invocation {
            program: PathBuf::from("/opt/homebrew/bin/claude"),
            args: vec![
                "mcp".into(),
                "add".into(),
                "my server".into(),
                "it's".into(),
            ],
            env: vec![
                ("CLAUDE_CONFIG_DIR".into(), None),
                ("CODEX_HOME".into(), Some(PathBuf::from("/Users/a/.codex"))),
            ],
            cwd: PathBuf::from("/"),
        };
        assert_eq!(
            inv.display(),
            "env -u CLAUDE_CONFIG_DIR CODEX_HOME=/Users/a/.codex /opt/homebrew/bin/claude mcp add 'my server' 'it'\\''s'"
        );
    }

    #[test]
    fn tail_keeps_the_end_and_masks_tokens() {
        let long = format!("{}end", "x".repeat(2 * MAX_OUTPUT));
        let t = tail(&long);
        assert!(t.starts_with('…') && t.ends_with("end"));
        assert_eq!(t.chars().count(), MAX_OUTPUT + 1);
        let masked = tail("token ghp_abcdefghijklmnopqrstuvwxyz0123456789 here");
        assert!(!masked.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
    }

    #[cfg(unix)]
    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "yardmaster-write-cli-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn runs_with_arguments_environment_and_working_folder() {
        let dir = temp("run");
        let out = dir.join("out.txt");
        let program = script(
            &dir,
            "fake",
            &format!(
                "printf '%s|' \"$@\" > {out}; printf '%s|%s|%s' \"$FAKE_HOME\" \"${{GONE-unset}}\" \"$(pwd)\" >> {out}; echo done",
                out = out.display()
            ),
        );
        let inv = Invocation {
            program,
            args: vec!["a b".into(), "--".into(), "-x".into()],
            // Set and then removed: the later entry wins, as it would for an inherited one.
            env: vec![
                ("FAKE_HOME".into(), Some(dir.join("h"))),
                ("GONE".into(), Some(dir.join("x"))),
                ("GONE".into(), None),
            ],
            cwd: dir.clone(),
        };
        assert_eq!(inv.run().unwrap(), "done");
        let written = std::fs::read_to_string(&out).unwrap();
        let cwd = std::fs::canonicalize(&dir).unwrap();
        assert_eq!(
            written,
            format!(
                "a b|--|-x|{}|unset|{}",
                dir.join("h").display(),
                cwd.display()
            )
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn failures_and_timeouts_are_reported() {
        let dir = temp("fail");
        let failing = Invocation {
            program: script(&dir, "fails", "echo 'no such thing' >&2; exit 3"),
            args: Vec::new(),
            env: Vec::new(),
            cwd: dir.clone(),
        };
        let err = failing.run().unwrap_err();
        assert!(
            err.contains("fails failed") && err.contains("no such thing"),
            "{err}"
        );

        let slow = Invocation {
            program: script(&dir, "slow", "sleep 5"),
            args: Vec::new(),
            env: Vec::new(),
            cwd: dir.clone(),
        };
        let started = Instant::now();
        let err = slow.run_for(Duration::from_millis(200)).unwrap_err();
        assert!(err.contains("did not finish"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(3));

        let missing = Invocation {
            program: dir.join("absent"),
            args: Vec::new(),
            env: Vec::new(),
            cwd: dir.clone(),
        };
        assert!(missing.run().unwrap_err().starts_with("cannot run absent"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn find_needs_an_executable_file() {
        let home = temp("find");
        let bin = home.join(".opencode").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("not-exec"), "x").unwrap();
        script(&bin, "yardmaster-fake-cli", "true");
        assert_eq!(
            find("yardmaster-fake-cli", &home),
            Some(bin.join("yardmaster-fake-cli"))
        );
        assert_eq!(find("not-exec", &home), None);
        assert_eq!(find("yardmaster-definitely-absent", &home), None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_left_holding_the_output_does_not_hang_capture() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ym-cli-daemon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("tool");
        std::fs::write(&program, "#!/bin/sh\necho started\n(sleep 20) &\nexit 0\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let inv = Invocation {
            program,
            args: Vec::new(),
            env: Vec::new(),
            cwd: dir.clone(),
        };
        let started = Instant::now();
        let out = inv.capture(Duration::from_secs(15)).unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(8),
            "{:?}",
            started.elapsed()
        );
        assert!(out.status.success());
        assert!(out.stderr.contains(OUTPUT_CUT), "{}", out.stderr);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
