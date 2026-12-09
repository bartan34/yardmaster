//! MCP health check: does a configured server start and answer?
//!
//! Runs only when the user asks (a click in the app, `yardmaster mcp check` on the
//! command line); the MCP server does not expose it. Nothing is written anywhere.
//!
//! - **stdio**: the server is started once, the way its agent would start it: its
//!   command and arguments, in its folder ([`launch::start_folder`]), with the
//!   environment values from its entry read at this moment ([`launch::launch_of`]) and
//!   handed to that one child only. It gets `initialize`, `notifications/initialized`,
//!   and `tools/list` (newline-delimited JSON-RPC); then its input is closed, it gets
//!   a second to exit, and it is ended if it has not. Only this child is ever ended,
//!   with `Child::kill`; no other process is touched.
//! - **HTTP** (streamable): the same requests are POSTed with the system `curl` (`-q`,
//!   so no `.curlrc`; no credentials, no configured headers, no redirects). 401 or 403
//!   means the server needs a sign-in that only the agent has. A URL that itself
//!   carries a credential is not requested.
//! - **SSE** (older remote servers): one GET for the event stream; an `endpoint` event
//!   means it answers.
//!
//! Every check ends within [`DEADLINE`]. What the child prints is shortened, scrubbed
//! of the environment values it was given, and redacted before it reaches a report;
//! tool names are kept, descriptions are not.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};
use yardmaster_core::redact::redact_text;
use yardmaster_core::Agent;

use crate::config::launch::{self, Launch};
use crate::config::{McpServer, Scope, Transport};
use crate::write::cli;

/// The longest one check may take.
pub const DEADLINE: Duration = Duration::from_secs(10);
/// The MCP revision Yardmaster speaks; servers answer with the one they support.
const PROTOCOL: &str = "2025-06-18";
/// Pages of `tools/list` followed.
const MAX_PAGES: usize = 10;
/// Tool names kept in a report.
const MAX_TOOLS: usize = 200;
/// Characters kept of one tool name, a version, or a server name.
const MAX_LABEL: usize = 80;
/// Characters kept of the server's error output.
const MAX_DETAIL: usize = 400;
/// Bytes read of one line or one HTTP response.
const MAX_MESSAGE: u64 = 8 * 1024 * 1024;
/// How long a server gets to exit after its input is closed.
const GRACE: Duration = Duration::from_secs(1);

/// What one check found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HealthCheck {
    /// The agent whose entry was checked.
    pub agent: Agent,
    /// The server name.
    pub name: String,
    /// User level, project, or local.
    pub scope: Scope,
    /// The project (project and local scope).
    pub project: Option<PathBuf>,
    /// The file the entry is in.
    pub source: PathBuf,
    /// `stdio`, `http`, `sse`, or `unknown`.
    pub transport: &'static str,
    /// The command line or URL, redacted.
    pub target: String,
    /// The verdict.
    pub outcome: HealthOutcome,
    /// `serverInfo.name`, when it answered.
    pub server_name: Option<String>,
    /// `serverInfo.version`, when it answered.
    pub server_version: Option<String>,
    /// The protocol revision it answered with.
    pub protocol: Option<String>,
    /// Its tools, by name, in its order.
    pub tools: Vec<String>,
    /// It has more tools than were kept.
    pub more_tools: bool,
    /// How long the check took.
    pub elapsed_ms: u64,
    /// A sentence for the user: what went wrong, or a note on what worked.
    pub detail: String,
}

/// The verdict of a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthOutcome {
    /// It started (or was reached) and answered `initialize`.
    Ok,
    /// It answered 401 or 403: the agent signs in, Yardmaster does not.
    NeedsSignIn,
    /// It could not be started, exited, or answered with an error.
    Failed,
    /// It did not answer within the deadline.
    TimedOut,
    /// Not attempted; `detail` says why.
    NotChecked,
}

impl HealthOutcome {
    /// `ok`, `needs sign-in`, …
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::NeedsSignIn => "needs sign-in",
            Self::Failed => "failed",
            Self::TimedOut => "timed out",
            Self::NotChecked => "not checked",
        }
    }
}

/// Where to look for programs and how long to wait.
#[derive(Debug, Clone)]
pub struct CheckOptions {
    /// The home folder (user-level servers start here; program lookup uses it).
    pub home: PathBuf,
    /// The longest one check may take.
    pub deadline: Duration,
    /// `curl` to use; found on `PATH` when `None`.
    pub curl: Option<PathBuf>,
}

impl CheckOptions {
    /// The defaults for `home`.
    #[must_use]
    pub fn new(home: impl Into<PathBuf>) -> Self {
        Self {
            home: home.into(),
            deadline: DEADLINE,
            curl: None,
        }
    }
}

/// Check one server.
#[must_use]
pub fn check_server(server: &McpServer, opts: &CheckOptions) -> HealthCheck {
    let started = Instant::now();
    let mut report = blank(server);
    let deadline = started + opts.deadline;
    match &server.transport {
        Transport::Stdio { command, args } => {
            check_stdio(server, command, args, opts, deadline, &mut report);
        }
        Transport::Http { url } => check_http(url, opts, deadline, &mut report),
        Transport::Sse { url } => check_sse(url, opts, deadline, &mut report),
        Transport::Unknown => {
            report.detail = "the entry has neither a command nor a URL".into();
        }
    }
    report.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    report
}

/// Check several servers, a few at a time, in the order given.
#[must_use]
pub fn check_servers(servers: &[&McpServer], opts: &CheckOptions) -> Vec<HealthCheck> {
    const AT_ONCE: usize = 6;
    let mut out = Vec::with_capacity(servers.len());
    for chunk in servers.chunks(AT_ONCE) {
        let results: Vec<HealthCheck> = std::thread::scope(|scope| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|server| scope.spawn(move || check_server(server, opts)))
                .collect();
            handles
                .into_iter()
                .zip(chunk)
                .map(|(h, server)| {
                    h.join().unwrap_or_else(|_| {
                        let mut r = blank(server);
                        r.outcome = HealthOutcome::Failed;
                        r.detail = "the check stopped unexpectedly".into();
                        r
                    })
                })
                .collect()
        });
        out.extend(results);
    }
    out
}

/// A report for `server` before anything was tried.
fn blank(server: &McpServer) -> HealthCheck {
    HealthCheck {
        agent: server.agent.clone(),
        name: server.name.clone(),
        scope: server.scope,
        project: server.project.clone(),
        source: server.source.clone(),
        transport: match server.transport {
            Transport::Stdio { .. } => "stdio",
            Transport::Http { .. } => "http",
            Transport::Sse { .. } => "sse",
            Transport::Unknown => "unknown",
        },
        target: redact_text(&server.transport.label()),
        outcome: HealthOutcome::NotChecked,
        server_name: None,
        server_version: None,
        protocol: None,
        tools: Vec::new(),
        more_tools: false,
        elapsed_ms: 0,
        detail: String::new(),
    }
}

// ---------------------------------------------------------------------------------
// stdio

/// Why a request got no result.
enum Fail {
    /// The deadline passed.
    Timeout,
    /// The server closed its output (it exited).
    Closed,
    /// It answered with a JSON-RPC error.
    Error(String),
    /// Writing to it failed.
    Write(String),
}

/// One running server: its input and the lines it prints.
struct Session {
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    deadline: Instant,
}

impl Session {
    fn send(&mut self, message: &Value) -> Result<(), Fail> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(Fail::Closed);
        };
        let mut line = message.to_string();
        line.push('\n');
        stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.flush())
            // A closed pipe means the server is gone (it exited before reading),
            // which a fast exit reaches before the write finishes on some systems.
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::BrokenPipe {
                    Fail::Closed
                } else {
                    Fail::Write(e.to_string())
                }
            })
    }

    fn request(&mut self, id: u64, method: &str, params: &Value) -> Result<Value, Fail> {
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        loop {
            let left = self.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Fail::Timeout);
            }
            let line = match self.lines.recv_timeout(left) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => return Err(Fail::Timeout),
                Err(RecvTimeoutError::Disconnected) => return Err(Fail::Closed),
            };
            let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
                continue; // a log line on stdout; not ours to judge here
            };
            if let Some(answer) = answer_request(&message) {
                self.send(&answer)?;
                continue;
            }
            if message.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            return rpc_result(&message);
        }
    }
}

/// A request from the server (`ping`, `roots/list`, …) gets an answer so it is never
/// left waiting: an empty result for `ping`, "not supported" otherwise.
fn answer_request(message: &Value) -> Option<Value> {
    let method = message.get("method")?.as_str()?;
    let id = message.get("id")?.clone();
    Some(if method == "ping" {
        json!({ "jsonrpc": "2.0", "id": id, "result": {} })
    } else {
        json!({ "jsonrpc": "2.0", "id": id,
                "error": { "code": -32601, "message": "not supported by a health check" } })
    })
}

fn rpc_result(message: &Value) -> Result<Value, Fail> {
    if let Some(error) = message.get("error") {
        let text = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("an error without a message");
        return Err(Fail::Error(text.to_owned()));
    }
    Ok(message.get("result").cloned().unwrap_or(Value::Null))
}

fn check_stdio(
    server: &McpServer,
    command: &str,
    args: &[String],
    opts: &CheckOptions,
    deadline: Instant,
    report: &mut HealthCheck,
) {
    let launch = match launch::launch_of(server) {
        Ok(launch) => launch,
        Err(why) => {
            report.detail = why;
            return;
        }
    };
    let scrub = Scrub::new(&launch);
    let folder = launch::start_folder(server, &launch, &opts.home);
    if !folder.is_dir() {
        report.outcome = HealthOutcome::Failed;
        report.detail = format!("its folder {} does not exist", folder.display());
        return;
    }
    let Some(program) = resolve(command, &folder, &opts.home) else {
        report.outcome = HealthOutcome::Failed;
        report.detail = format!(
            "{} was not found on PATH or in the usual install folders",
            scrub.text(command)
        );
        return;
    };
    let mut child = match spawn(&program, args, &folder, &launch) {
        Ok(child) => child,
        Err(e) => {
            report.outcome = HealthOutcome::Failed;
            report.detail = scrub.text(&format!("cannot start {command}: {e}"));
            return;
        }
    };
    let stderr = collect(child.stderr.take());
    let lines = read_lines(child.stdout.take());
    let mut session = Session {
        stdin: child.stdin.take(),
        lines,
        deadline,
    };

    talk(&mut session, &scrub, report);

    // Close its input, give it a moment, then end it if it is still there.
    session.stdin = None;
    let exited = wait_for(
        &mut child,
        GRACE
            .min(deadline.saturating_duration_since(Instant::now()))
            .max(Duration::from_millis(200)),
    );
    if !exited {
        let _ = child.kill();
        let _ = child.wait();
    }
    if report.outcome != HealthOutcome::Ok {
        let err = scrub.tail(&stderr.text());
        if !err.is_empty() {
            if !report.detail.is_empty() {
                report.detail.push_str(": ");
            }
            report.detail.push_str(&err);
        }
    }
}

/// The conversation: `initialize`, `notifications/initialized`, `tools/list`.
fn talk(session: &mut Session, scrub: &Scrub, report: &mut HealthCheck) {
    let init = session.request(
        1,
        "initialize",
        &json!({
            "protocolVersion": PROTOCOL,
            "capabilities": {},
            "clientInfo": { "name": "yardmaster", "version": env!("CARGO_PKG_VERSION") },
        }),
    );
    let result = match init {
        Ok(result) => result,
        Err(fail) => {
            fail_report(report, &fail, scrub, "initialize");
            return;
        }
    };
    read_init(&result, scrub, report);
    report.outcome = HealthOutcome::Ok;
    if session
        .send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .is_err()
    {
        report.detail = "it answered initialize, then closed its input".into();
        return;
    }
    if result.pointer("/capabilities/tools").is_none() {
        report.detail = "it offers no tools".into();
        return;
    }
    let mut cursor: Option<String> = None;
    for page in 0..MAX_PAGES {
        let params = cursor
            .as_ref()
            .map_or_else(|| json!({}), |c| json!({ "cursor": c }));
        match session.request(2 + page as u64, "tools/list", &params) {
            Ok(list) => {
                add_tools(&list, scrub, report);
                cursor = list
                    .get("nextCursor")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if cursor.is_none() {
                    return;
                }
            }
            Err(fail) => {
                let mut partial = report.clone();
                fail_report(&mut partial, &fail, scrub, "tools/list");
                report.detail = format!("it answered initialize, but {}", partial.detail);
                return;
            }
        }
    }
    report.more_tools = true;
}

fn fail_report(report: &mut HealthCheck, fail: &Fail, scrub: &Scrub, step: &str) {
    match fail {
        Fail::Timeout => {
            report.outcome = HealthOutcome::TimedOut;
            report.detail = format!("no answer to {step} in time");
        }
        Fail::Closed => {
            report.outcome = HealthOutcome::Failed;
            report.detail = format!("it exited before answering {step}");
        }
        Fail::Error(message) => {
            report.outcome = HealthOutcome::Failed;
            report.detail = format!("{step} failed: {}", scrub.label(message, MAX_DETAIL));
        }
        Fail::Write(e) => {
            report.outcome = HealthOutcome::Failed;
            report.detail = format!("it stopped reading its input ({})", scrub.text(e));
        }
    }
}

fn read_init(result: &Value, scrub: &Scrub, report: &mut HealthCheck) {
    let text = |p: &str| result.pointer(p).and_then(Value::as_str);
    report.server_name = text("/serverInfo/name").map(|s| scrub.label(s, MAX_LABEL));
    report.server_version = text("/serverInfo/version").map(|s| scrub.label(s, MAX_LABEL));
    report.protocol = text("/protocolVersion").map(|s| scrub.label(s, MAX_LABEL));
}

fn add_tools(list: &Value, scrub: &Scrub, report: &mut HealthCheck) {
    let Some(tools) = list.get("tools").and_then(Value::as_array) else {
        return;
    };
    for tool in tools {
        let Some(name) = tool.get("name").and_then(Value::as_str) else {
            continue;
        };
        if report.tools.len() == MAX_TOOLS {
            report.more_tools = true;
            return;
        }
        report.tools.push(scrub.label(name, MAX_LABEL));
    }
}

/// The program: a path as given (relative to the server's folder), else a name looked
/// up on `PATH` and in the usual install folders.
fn resolve(command: &str, folder: &Path, home: &Path) -> Option<PathBuf> {
    let path = Path::new(command);
    if path.components().count() > 1 || path.is_absolute() {
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            folder.join(path)
        };
        return full.is_file().then_some(full);
    }
    cli::find(command, home)
}

fn spawn(
    program: &Path,
    args: &[String],
    folder: &Path,
    launch: &Launch,
) -> std::io::Result<Child> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(folder)
        .env("PATH", cli::child_path(program))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in launch.env() {
        cmd.env(key, value);
    }
    yardmaster_core::no_console_window(&mut cmd);
    #[cfg(unix)]
    {
        // Its own process group: a Ctrl-C meant for Yardmaster's terminal is not its.
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn()
}

/// The server's output, one line at a time, on a channel (closed when it exits).
fn read_lines<R: Read + Send + 'static>(pipe: Option<R>) -> Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let Some(pipe) = pipe else { return };
        let mut reader = BufReader::new(pipe);
        loop {
            let mut buf = Vec::new();
            match reader
                .by_ref()
                .take(MAX_MESSAGE)
                .read_until(b'\n', &mut buf)
            {
                Ok(0) | Err(_) => return,
                Ok(_) => {
                    if tx.send(String::from_utf8_lossy(&buf).into_owned()).is_err() {
                        return;
                    }
                }
            }
        }
    });
    rx
}

/// What a pipe has delivered so far, readable at any time. Joining a reader could wait
/// forever when a grandchild (`node` under `npx`) keeps the pipe open after the child
/// is gone; this never waits.
struct Collected(Arc<Mutex<Vec<u8>>>);

impl Collected {
    fn text(&self) -> String {
        let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Keep the last [`MAX_MESSAGE`] bytes a pipe delivers, on a thread of its own.
fn collect<R: Read + Send + 'static>(pipe: Option<R>) -> Collected {
    let shared = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&shared);
    std::thread::spawn(move || {
        let Some(mut pipe) = pipe else { return };
        let mut chunk = [0u8; 4096];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    let mut buf = sink.lock().unwrap_or_else(PoisonError::into_inner);
                    buf.extend_from_slice(&chunk[..n]);
                    let max = usize::try_from(MAX_MESSAGE).unwrap_or(usize::MAX);
                    if buf.len() > max {
                        let cut = buf.len() - max;
                        buf.drain(..cut);
                    }
                }
            }
        }
    });
    Collected(shared)
}

/// The child exited within `limit`.
fn wait_for(child: &mut Child, limit: Duration) -> bool {
    let until = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) | Err(_) => return false,
        }
    }
}

// ---------------------------------------------------------------------------------
// HTTP and SSE, through curl

/// One HTTP answer.
#[derive(Debug, Default)]
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Why curl gave no answer.
enum CurlFail {
    Timeout,
    Other(String),
}

fn check_http(url: &str, opts: &CheckOptions, deadline: Instant, report: &mut HealthCheck) {
    let Some(curl) = remote_preflight(url, opts, report) else {
        return;
    };
    let scrub = Scrub::none();
    let init = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": PROTOCOL,
            "capabilities": {},
            "clientInfo": { "name": "yardmaster", "version": env!("CARGO_PKG_VERSION") },
        },
    });
    let reply = match post(&curl, url, &init, &[], deadline) {
        Ok(reply) => reply,
        Err(fail) => return curl_failed(report, fail),
    };
    if !http_status_ok(&reply, report) {
        return;
    }
    let Some(message) = rpc_in_body(&reply, 1) else {
        report.outcome = HealthOutcome::Failed;
        report.detail = format!(
            "HTTP {} but no answer to initialize in the body",
            reply.status
        );
        return;
    };
    let result = match rpc_result(&message) {
        Ok(result) => result,
        Err(fail) => return fail_report(report, &fail, &scrub, "initialize"),
    };
    read_init(&result, &scrub, report);
    report.outcome = HealthOutcome::Ok;

    let mut headers = Vec::new();
    if let Some(id) = reply.header("mcp-session-id").filter(|v| header_safe(v)) {
        headers.push(format!("Mcp-Session-Id: {id}"));
    }
    if let Some(version) = report.protocol.as_deref().filter(|v| header_safe(v)) {
        headers.push(format!("MCP-Protocol-Version: {version}"));
    }
    let initialized = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let _ = post(&curl, url, &initialized, &headers, deadline);
    if result.pointer("/capabilities/tools").is_none() {
        report.detail = "it offers no tools".into();
        return;
    }
    let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} });
    match post(&curl, url, &list, &headers, deadline) {
        Ok(reply) if (200..300).contains(&reply.status) => match rpc_in_body(&reply, 2) {
            Some(message) => match rpc_result(&message) {
                Ok(list) => {
                    add_tools(&list, &scrub, report);
                    report.more_tools |= list.get("nextCursor").is_some_and(Value::is_string);
                }
                Err(_) => report.detail = "it answered initialize, but not tools/list".into(),
            },
            None => report.detail = "it answered initialize, but not tools/list".into(),
        },
        Ok(reply) => {
            report.detail = format!(
                "it answered initialize, then HTTP {} to tools/list",
                reply.status
            );
        }
        Err(_) => report.detail = "it answered initialize, but not tools/list in time".into(),
    }
}

fn check_sse(url: &str, opts: &CheckOptions, deadline: Instant, report: &mut HealthCheck) {
    let Some(curl) = remote_preflight(url, opts, report) else {
        return;
    };
    // The stream stays open; read for a few seconds and judge what arrived.
    let window = deadline
        .saturating_duration_since(Instant::now())
        .min(Duration::from_secs(4));
    let args = vec![
        "--no-buffer".to_owned(),
        "--header".to_owned(),
        "Accept: text/event-stream".to_owned(),
    ];
    let reply = match curl_run(&curl, url, &args, None, Instant::now() + window, true) {
        Ok(reply) => reply,
        Err(fail) => return curl_failed(report, fail),
    };
    if !http_status_ok(&reply, report) {
        return;
    }
    if reply
        .body
        .lines()
        .any(|l| l.trim() == "event: endpoint" || l.trim() == "event:endpoint")
    {
        report.outcome = HealthOutcome::Ok;
        report.detail =
            "it answers over the older SSE transport; its tools are listed by the agent".into();
    } else {
        report.outcome = HealthOutcome::Failed;
        report.detail = "it answered, but sent no endpoint event".into();
    }
}

/// `curl` to use, or a report saying why the URL is not requested.
fn remote_preflight(url: &str, opts: &CheckOptions, report: &mut HealthCheck) -> Option<PathBuf> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        report.detail = "only http and https URLs are checked".into();
        return None;
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        report.detail = "its URL contains whitespace or control characters".into();
        return None;
    }
    if redact_text(url) != url {
        report.detail =
            "its URL carries a credential, so Yardmaster does not send it; check it from the agent"
                .into();
        return None;
    }
    let curl = opts
        .curl
        .clone()
        .or_else(|| crate::claude_limits::http::curl_path_in(&opts.home));
    if curl.is_none() {
        report.detail = "curl was not found, so remote servers cannot be checked".into();
    }
    curl
}

/// A 2xx goes on; 401/403 is a sign-in; anything else is a failure.
fn http_status_ok(reply: &Reply, report: &mut HealthCheck) -> bool {
    match reply.status {
        200..=299 => true,
        401 | 403 => {
            report.outcome = HealthOutcome::NeedsSignIn;
            report.detail = format!(
                "HTTP {}: it needs the sign-in the agent holds (OAuth or a token)",
                reply.status
            );
            false
        }
        300..=399 => {
            report.outcome = HealthOutcome::Failed;
            report.detail = format!(
                "HTTP {}: it redirects{}",
                reply.status,
                reply
                    .header("location")
                    .map(|l| format!(" to {}", redact_text(l)))
                    .unwrap_or_default()
            );
            false
        }
        status => {
            report.outcome = HealthOutcome::Failed;
            report.detail = format!("HTTP {status}: not an MCP endpoint, or it is down");
            false
        }
    }
}

fn curl_failed(report: &mut HealthCheck, fail: CurlFail) {
    match fail {
        CurlFail::Timeout => {
            report.outcome = HealthOutcome::TimedOut;
            report.detail = "no answer in time".into();
        }
        CurlFail::Other(why) => {
            report.outcome = HealthOutcome::Failed;
            report.detail = why;
        }
    }
}

fn post(
    curl: &Path,
    url: &str,
    body: &Value,
    headers: &[String],
    deadline: Instant,
) -> Result<Reply, CurlFail> {
    let mut args = vec![
        "--request".to_owned(),
        "POST".to_owned(),
        "--header".to_owned(),
        "Content-Type: application/json".to_owned(),
        "--header".to_owned(),
        "Accept: application/json, text/event-stream".to_owned(),
        "--data-binary".to_owned(),
        "@-".to_owned(),
    ];
    for h in headers {
        args.push("--header".to_owned());
        args.push(h.clone());
    }
    curl_run(curl, url, &args, Some(body.to_string()), deadline, false)
}

/// Run curl once. `streaming`: a timeout with an answer already received is fine.
fn curl_run(
    curl: &Path,
    url: &str,
    extra: &[String],
    stdin: Option<String>,
    deadline: Instant,
    streaming: bool,
) -> Result<Reply, CurlFail> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left < Duration::from_millis(200) {
        return Err(CurlFail::Timeout);
    }
    let mut args: Vec<String> = vec![
        "-q".to_owned(), // must come first: no .curlrc
        "--silent".to_owned(),
        "--show-error".to_owned(),
        "--globoff".to_owned(),
        "--include".to_owned(),
        "--proto".to_owned(),
        "=http,https".to_owned(),
        "--max-time".to_owned(),
        format!("{:.1}", left.as_secs_f64()),
    ];
    args.extend(extra.iter().cloned());
    args.push("--url".to_owned());
    args.push(url.to_owned());
    let mut cmd = Command::new(curl);
    cmd.args(&args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    yardmaster_core::no_console_window(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| CurlFail::Other(format!("cannot run curl: {e}")))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes());
    }
    let out = cli::drain(child.stdout.take().map(|o| o.take(MAX_MESSAGE)));
    let err = cli::drain(child.stderr.take().map(|e| e.take(MAX_MESSAGE)));
    // curl ends itself at --max-time; this is only a backstop.
    let timed_out = !wait_for(&mut child, left + Duration::from_secs(2));
    if timed_out {
        let _ = child.kill();
        let _ = child.wait();
    }
    let status = child.wait().ok().and_then(|s| s.code());
    let raw = out.join().unwrap_or_default();
    let err = err.join().unwrap_or_default();
    let parsed = split_response(&raw);
    if timed_out {
        return match parsed {
            Some(reply) if streaming || !reply.body.is_empty() => Ok(reply),
            _ => Err(CurlFail::Timeout),
        };
    }
    match (status, parsed) {
        (Some(0), Some(reply)) => Ok(reply),
        (Some(28), Some(reply)) if streaming || !reply.body.is_empty() => Ok(reply),
        (Some(28), _) => Err(CurlFail::Timeout),
        (_, Some(reply)) if reply.status >= 400 => Ok(reply),
        _ => {
            let why = redact_text(err.trim());
            Err(CurlFail::Other(if why.is_empty() {
                "no HTTP answer".to_owned()
            } else {
                shorten(&why, MAX_DETAIL)
            }))
        }
    }
}

/// curl's `--include` output: the final status line, its headers, and the body. Proxy
/// `CONNECT` answers and `1xx` interim answers before it are skipped.
fn split_response(raw: &str) -> Option<Reply> {
    let mut rest = raw;
    loop {
        if !rest.starts_with("HTTP/") {
            return None;
        }
        let (head, body) = match (rest.find("\r\n\r\n"), rest.find("\n\n")) {
            (Some(i), _) => (&rest[..i], &rest[i + 4..]),
            (None, Some(i)) => (&rest[..i], &rest[i + 2..]),
            (None, None) => (rest, ""),
        };
        let status: u16 = head
            .lines()
            .next()?
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()?;
        if (100..200).contains(&status) || (body.starts_with("HTTP/") && status == 200) {
            rest = body;
            continue;
        }
        let headers = head
            .lines()
            .skip(1)
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
            .collect();
        return Some(Reply {
            status,
            headers,
            body: body.to_owned(),
        });
    }
}

/// The JSON-RPC message with `id` in a JSON or an event-stream body.
fn rpc_in_body(reply: &Reply, id: u64) -> Option<Value> {
    let is_stream = reply
        .header("content-type")
        .is_some_and(|t| t.to_ascii_lowercase().contains("text/event-stream"));
    let candidates: Vec<Value> = if is_stream {
        let mut events = Vec::new();
        let mut data = String::new();
        for line in reply.body.lines().chain(std::iter::once("")) {
            let line = line.trim_end_matches('\r');
            if let Some(chunk) = line.strip_prefix("data:") {
                data.push_str(chunk.trim_start());
            } else if line.is_empty() && !data.is_empty() {
                if let Ok(value) = serde_json::from_str(&data) {
                    events.push(value);
                }
                data.clear();
            }
        }
        events
    } else {
        match serde_json::from_str::<Value>(reply.body.trim()) {
            Ok(Value::Array(items)) => items,
            Ok(value) => vec![value],
            Err(_) => Vec::new(),
        }
    };
    candidates
        .into_iter()
        .find(|m| m.get("id").and_then(Value::as_u64) == Some(id))
}

fn header_safe(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && value.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

// ---------------------------------------------------------------------------------
// Scrubbing

/// Removes the environment values a server was given from anything it printed, then
/// redacts credential shapes.
struct Scrub {
    values: Vec<String>,
}

impl Scrub {
    fn new(launch: &Launch) -> Self {
        let mut values: Vec<String> = launch.values().into_iter().map(str::to_owned).collect();
        // Longest first, so a value containing another is replaced whole.
        values.sort_by_key(|v| std::cmp::Reverse(v.len()));
        Self { values }
    }

    fn none() -> Self {
        Self { values: Vec::new() }
    }

    fn text(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for value in &self.values {
            out = out.replace(value.as_str(), "[env value]");
        }
        redact_text(&out)
    }

    /// One short label: a single line, at most `max` characters.
    fn label(&self, text: &str, max: usize) -> String {
        let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        shorten(&self.text(&one_line), max)
    }

    /// The end of the server's error output, on one line.
    fn tail(&self, text: &str) -> String {
        let clean = self.text(text.trim());
        let one_line = clean.split_whitespace().collect::<Vec<_>>().join(" ");
        let count = one_line.chars().count();
        if count <= MAX_DETAIL {
            return one_line;
        }
        format!(
            "…{}",
            one_line
                .chars()
                .skip(count - MAX_DETAIL)
                .collect::<String>()
        )
    }
}

fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    format!("{}…", text.chars().take(max).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("yardmaster-health-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn splits_curl_output_past_interim_answers() {
        let raw = "HTTP/1.1 200 Connection established\r\n\r\nHTTP/1.1 100 Continue\r\n\r\nHTTP/2 401\r\nWWW-Authenticate: Bearer\r\ncontent-type: application/json\r\n\r\n{\"error\":\"x\"}";
        let reply = split_response(raw).unwrap();
        assert_eq!(reply.status, 401);
        assert_eq!(reply.header("www-authenticate"), Some("Bearer"));
        assert_eq!(reply.body, "{\"error\":\"x\"}");
        assert!(split_response("curl: (6) Could not resolve host").is_none());
    }

    #[test]
    fn finds_the_answer_in_json_and_event_stream_bodies() {
        let json_reply = Reply {
            status: 200,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#.into(),
        };
        assert!(rpc_in_body(&json_reply, 1).is_some());
        assert!(rpc_in_body(&json_reply, 2).is_none());
        let stream = Reply {
            status: 200,
            headers: vec![("content-type".into(), "text/event-stream".into())],
            body: "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"note\"}\n\nevent: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\n\n".replace(",\n\n", ",\"result\":{}}\n\n"),
        };
        assert!(rpc_in_body(&stream, 2).is_some());
    }

    #[test]
    fn scrub_removes_env_values_and_credentials() {
        let scrub = Scrub {
            values: vec!["hunter2-long-value".into()],
        };
        let out = scrub.text(
            "auth failed for hunter2-long-value with ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        );
        assert!(!out.contains("hunter2-long-value"));
        assert!(!out.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
        assert!(out.contains("[env value]"));
        assert_eq!(shorten("abcdef", 3), "abc…");
    }

    fn server(transport: Transport, source: &Path) -> McpServer {
        McpServer {
            agent: Agent::ClaudeCode,
            name: "srv".into(),
            scope: Scope::User,
            project: None,
            source: source.to_path_buf(),
            identity: transport.identity(),
            transport,
            enabled: true,
            env_keys: Vec::new(),
            has_secrets: false,
        }
    }

    #[test]
    fn credential_urls_and_unknown_entries_are_not_checked() {
        let dir = temp("pre");
        let opts = CheckOptions::new(&dir);
        let leaky = server(
            Transport::Http {
                url: "https://user:pa55word@example.com/mcp".into(),
            },
            &dir.join("x.json"),
        );
        let r = check_server(&leaky, &opts);
        assert_eq!(r.outcome, HealthOutcome::NotChecked);
        assert!(r.detail.contains("credential"));
        assert!(!r.target.contains("pa55word"));
        let r = check_server(&server(Transport::Unknown, &dir.join("x.json")), &opts);
        assert_eq!(r.outcome, HealthOutcome::NotChecked);
        let ftp = server(
            Transport::Http {
                url: "ftp://example.com".into(),
            },
            &dir.join("x.json"),
        );
        assert_eq!(check_server(&ftp, &opts).outcome, HealthOutcome::NotChecked);
        let ws = server(
            Transport::Http {
                url: "https://example.com/mcp\n--config".into(),
            },
            &dir.join("x.json"),
        );
        assert_eq!(check_server(&ws, &opts).outcome, HealthOutcome::NotChecked);
        let _ = fs::remove_dir_all(&dir);
    }

    /// A stdio transport that runs `script` through `/bin/sh` instead of executing the
    /// file itself: on Linux, executing a file another test thread's fork still holds
    /// open for writing fails with ETXTBSY ("Text file busy"); reading it never does.
    #[cfg(unix)]
    fn sh(script: &Path) -> Transport {
        Transport::Stdio {
            command: "/bin/sh".to_owned(),
            args: vec![script.to_string_lossy().into_owned()],
        }
    }

    #[cfg(unix)]
    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// A fake stdio server: answers initialize (name from $FAKE_NAME) and tools/list.
    #[cfg(unix)]
    const FAKE_SERVER: &str = r#"
echo "starting with $FAKE_SECRET" >&2
echo "a log line on stdout"
while IFS= read -r line; do
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"%s","version":"1.2.3"}}}\n' "$FAKE_NAME" ;;
    *'"tools/list"'*) printf '{"jsonrpc":"2.0","method":"ping","id":"p1"}\n{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"search"},{"name":"leak-%s"}]}}\n' "$FAKE_SECRET" ;;
  esac
done
"#;

    #[cfg(unix)]
    #[test]
    fn a_stdio_server_answers_with_its_env_and_nothing_leaks() {
        let dir = temp("stdio");
        let program = script(&dir, "fake-mcp", FAKE_SERVER);
        let source = dir.join(".claude.json");
        fs::write(
            &source,
            format!(
                r#"{{ "mcpServers": {{ "srv": {{ "command": "{}", "env": {{ "FAKE_NAME": "fk", "FAKE_SECRET": "s3cr3t-value-123" }} }} }} }}"#,
                program.display()
            ),
        )
        .unwrap();
        let srv = server(sh(&program), &source);
        let r = check_server(&srv, &CheckOptions::new(&dir));
        assert_eq!(r.outcome, HealthOutcome::Ok, "{r:?}");
        assert_eq!(r.server_name.as_deref(), Some("fk"));
        assert_eq!(r.server_version.as_deref(), Some("1.2.3"));
        assert_eq!(r.tools, ["search", "leak-[env value]"]);
        let shown = serde_json::to_string(&r).unwrap();
        assert!(!shown.contains("s3cr3t-value-123"), "{shown}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn failures_exit_and_timeout_are_reported() {
        let dir = temp("fail");
        let source = dir.join(".claude.json");
        let exits = script(&dir, "exits", "echo \"boom $FAKE_SECRET\" >&2; exit 1");
        let silent = script(&dir, "silent", "sleep 30");
        fs::write(
            &source,
            r#"{ "mcpServers": { "srv": { "command": "x", "env": { "FAKE_SECRET": "very-secret-1" } } } }"#,
        )
        .unwrap();
        let r = check_server(&server(sh(&exits), &source), &CheckOptions::new(&dir));
        assert_eq!(r.outcome, HealthOutcome::Failed);
        assert!(
            r.detail.contains("exited") && r.detail.contains("boom [env value]"),
            "{}",
            r.detail
        );

        let mut quick = CheckOptions::new(&dir);
        quick.deadline = Duration::from_millis(400);
        let started = Instant::now();
        let r = check_server(&server(sh(&silent), &source), &quick);
        assert_eq!(r.outcome, HealthOutcome::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(5));

        let absent = Transport::Stdio {
            command: dir.join("absent").to_string_lossy().into_owned(),
            args: Vec::new(),
        };
        let r = check_server(&server(absent, &source), &CheckOptions::new(&dir));
        assert_eq!(r.outcome, HealthOutcome::Failed);
        assert!(r.detail.contains("not found"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn http_through_a_fake_curl() {
        let dir = temp("http");
        // Answers 401 unless the request carries no session (first call) and the URL is /open.
        let curl = script(
            &dir,
            "curl",
            r#"
for a in "$@"; do last="$a"; done
[ "$1" = "-q" ] || { echo "first argument must be -q" >&2; exit 2; }
body=$(cat)
case "$last" in
  */locked) printf 'HTTP/2 401\r\nwww-authenticate: Bearer\r\n\r\n' ;;
  */open)
    case "$body" in
      *initialize*) printf 'HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nMcp-Session-Id: abc123\r\n\r\nevent: message\ndata: {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"remote","version":"9"}}}\n\n' ;;
      *tools/list*) printf 'HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"get"}]}}' ;;
      *) printf 'HTTP/1.1 202 Accepted\r\n\r\n' ;;
    esac ;;
  *) echo "curl: (6) Could not resolve host" >&2; exit 6 ;;
esac
"#,
        );
        let mut opts = CheckOptions::new(&dir);
        opts.curl = Some(curl);
        let http = |url: &str| {
            server(
                Transport::Http {
                    url: url.to_owned(),
                },
                &dir.join("x.json"),
            )
        };
        let r = check_server(&http("https://example.test/open"), &opts);
        assert_eq!(r.outcome, HealthOutcome::Ok, "{r:?}");
        assert_eq!(r.server_name.as_deref(), Some("remote"));
        assert_eq!(r.tools, ["get"]);
        let r = check_server(&http("https://example.test/locked"), &opts);
        assert_eq!(r.outcome, HealthOutcome::NeedsSignIn);
        let r = check_server(&http("https://nowhere.test/x"), &opts);
        assert_eq!(r.outcome, HealthOutcome::Failed);
        assert!(r.detail.contains("resolve"), "{}", r.detail);
        let _ = fs::remove_dir_all(&dir);
    }
}
