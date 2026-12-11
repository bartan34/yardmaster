//! Running the outside programs the Spotlight page needs, behind a trait so tests use
//! fakes. Every program is called by absolute path, with a deadline; a program that
//! passes it is ended by its handle (`Child::kill`), never by pid.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What a program printed and how it ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// Exit code; `None` when it was killed or ended by a signal.
    pub code: Option<i32>,
    /// Standard output, lossily decoded, at most 4 MiB.
    pub stdout: String,
    /// Whether the deadline ended it.
    pub timed_out: bool,
}

impl Output {
    /// Exited with 0 before the deadline.
    #[must_use]
    pub fn ok(&self) -> bool {
        self.code == Some(0) && !self.timed_out
    }
}

/// Runs a program and collects its output.
pub trait Runner: Send + Sync {
    /// Runs `program` with `args`, `stdin` written to it (closed when `None`), ended by
    /// its handle after `timeout`.
    ///
    /// # Errors
    ///
    /// When it cannot be started.
    fn run(
        &self,
        program: &Path,
        args: &[OsString],
        stdin: Option<&[u8]>,
        timeout: Duration,
    ) -> io::Result<Output>;
}

/// Runs real programs.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemRunner;

const MAX_OUTPUT: u64 = 4 * 1024 * 1024;

impl Runner for SystemRunner {
    fn run(
        &self,
        program: &Path,
        args: &[OsString],
        stdin: Option<&[u8]>,
        timeout: Duration,
    ) -> io::Result<Output> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env("LC_ALL", "C");
        yardmaster_core::no_console_window(&mut cmd);
        let mut child = cmd.spawn()?;
        let writer = stdin.map(|bytes| {
            let bytes = bytes.to_vec();
            let pipe = child.stdin.take();
            std::thread::spawn(move || {
                if let Some(mut p) = pipe {
                    let _ = p.write_all(&bytes);
                }
            })
        });
        let out = child.stdout.take();
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut o) = out {
                let _ = (&mut o).take(MAX_OUTPUT).read_to_end(&mut buf);
                // Keep draining past the cap so a talkative child is not blocked on a
                // full pipe until the deadline.
                let _ = io::copy(&mut o, &mut io::sink());
            }
            String::from_utf8_lossy(&buf).into_owned()
        });
        let deadline = Instant::now() + timeout;
        let (code, timed_out) = loop {
            match child.try_wait() {
                Ok(Some(status)) => break (status.code(), false),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break (None, true);
                }
            }
        };
        if let Some(w) = writer {
            let _ = w.join();
        }
        let stdout = reader.join().unwrap_or_default();
        Ok(Output {
            code,
            stdout,
            timed_out,
        })
    }
}

#[cfg(test)]
#[cfg(unix)]
pub(crate) mod fake {
    //! A [`Runner`] that answers from a closure and records every call.

    use super::{Output, Runner};
    use std::ffi::OsString;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::Duration;

    /// One recorded call.
    #[derive(Debug, Clone)]
    pub struct Call {
        pub program: PathBuf,
        pub args: Vec<String>,
        pub stdin: Option<String>,
    }

    type Answer = dyn Fn(&Call) -> io::Result<Output> + Send + Sync;

    pub struct Fake {
        pub calls: Mutex<Vec<Call>>,
        answer: Box<Answer>,
    }

    impl Fake {
        pub fn new(answer: impl Fn(&Call) -> io::Result<Output> + Send + Sync + 'static) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                answer: Box::new(answer),
            }
        }

        pub fn calls(&self) -> Vec<Call> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[allow(clippy::unnecessary_wraps)] // matches what `Runner::run` returns
    pub fn ok(stdout: impl Into<String>) -> io::Result<Output> {
        Ok(Output {
            code: Some(0),
            stdout: stdout.into(),
            timed_out: false,
        })
    }

    impl Runner for Fake {
        fn run(
            &self,
            program: &Path,
            args: &[OsString],
            stdin: Option<&[u8]>,
            _timeout: Duration,
        ) -> io::Result<Output> {
            let call = Call {
                program: program.to_path_buf(),
                args: args
                    .iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect(),
                stdin: stdin.map(|s| String::from_utf8_lossy(s).into_owned()),
            };
            let out = (self.answer)(&call);
            self.calls.lock().unwrap().push(call);
            out
        }
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    #[test]
    fn runs_with_stdin_and_deadline() {
        let out = SystemRunner
            .run(
                Path::new("/bin/cat"),
                &[],
                Some(b"hello"),
                Duration::from_secs(5),
            )
            .unwrap();
        assert!(out.ok());
        assert_eq!(out.stdout, "hello");
        let slow = SystemRunner
            .run(
                Path::new("/bin/sleep"),
                &["5".into()],
                None,
                Duration::from_millis(100),
            )
            .unwrap();
        assert!(slow.timed_out);
        assert!(!slow.ok());
    }
}
