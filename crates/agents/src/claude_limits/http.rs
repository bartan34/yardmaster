//! One HTTPS GET through the system's `curl`, with every header (the token or cookie
//! among them) handed over on stdin as a curl config, never on the command line, so no
//! other process can read it from the process list. `-q` comes first so the user's
//! `~/.curlrc` is not read; only `https` is allowed and redirects are not followed.
//!
//! `curl` ships with macOS, Windows 10 and later, and nearly every Linux; without it the
//! network sources report that and the CLI source still works.

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The most a response body may weigh.
const MAX_BODY: u64 = 1024 * 1024;
/// Marks the status line curl appends after the body.
const STATUS_MARK: &str = "\n@@yardmaster-status@@ ";

/// One GET request.
pub(crate) struct Request<'a> {
    pub url: &'a str,
    /// Name and value; values are checked by [`header_ok`] before they reach curl.
    pub headers: Vec<(&'static str, String)>,
    pub timeout: Duration,
}

/// What came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Response {
    pub status: u16,
    /// `Retry-After` in seconds, when sent as a number.
    pub retry_after_secs: Option<u64>,
    /// `cf-mitigated`, Cloudflare's challenge marker.
    pub cf_mitigated: bool,
    pub body: Vec<u8>,
}

/// One POST to a server on this machine (`127.0.0.1` only), such as the Gemini app's
/// local agent server. The body is JSON Yardmaster wrote itself.
pub(crate) struct LocalPost<'a> {
    pub port: u16,
    /// The path, `/` and letters, digits, `.`, `_`, `-` only.
    pub path: &'a str,
    pub headers: Vec<(&'static str, String)>,
    pub body: &'a str,
    pub timeout: Duration,
    /// HTTPS with the server's self-signed certificate accepted. Only ever on
    /// `127.0.0.1`, where the certificate cannot be checked against anything.
    pub tls: bool,
}

/// Something that can send a GET. Tests use canned responses.
pub(crate) trait Http {
    /// The response, or why there is none (no curl, timeout, network error).
    fn get(&self, request: &Request<'_>) -> Result<Response, String>;

    /// [`Http::get`] for a large public document (a price list), whose body may weigh
    /// up to `max_body` bytes instead of the usual 1 MiB. Same rules otherwise.
    fn get_document(&self, request: &Request<'_>, max_body: u64) -> Result<Response, String> {
        let _ = max_body;
        self.get(request)
    }

    /// An HTTPS POST of `body`, JSON Yardmaster wrote itself, under the same rules as
    /// [`Http::get`] (`https` only, no redirects, headers on stdin).
    fn post(&self, _request: &Request<'_>, _body: &str) -> Result<Response, String> {
        Err("POST requests are not supported here".to_owned())
    }

    /// A POST to this machine; see [`LocalPost`].
    fn post_local(&self, _request: &LocalPost<'_>) -> Result<Response, String> {
        Err("local requests are not supported here".to_owned())
    }

    /// The processes listening on TCP `port` on this machine, so a caller can check a
    /// local server is the one it expects before sending it a token. Empty when unknown.
    fn local_listeners(&self, _port: u16) -> Vec<u32> {
        Vec::new()
    }
}

/// The system's `curl`.
pub(crate) struct Curl;

impl Http for Curl {
    fn get(&self, request: &Request<'_>) -> Result<Response, String> {
        let program = curl_path().ok_or_else(|| "curl is not installed".to_owned())?;
        let config = config_text(request)?;
        run(&program, &config, request.timeout, MAX_BODY)
    }

    fn get_document(&self, request: &Request<'_>, max_body: u64) -> Result<Response, String> {
        let program = curl_path().ok_or_else(|| "curl is not installed".to_owned())?;
        let config = config_text_capped(request, max_body)?;
        run(&program, &config, request.timeout, max_body)
    }

    fn post(&self, request: &Request<'_>, body: &str) -> Result<Response, String> {
        let program = curl_path().ok_or_else(|| "curl is not installed".to_owned())?;
        let mut config = config_text(request)?;
        config.push_str(&body_line(body)?);
        run(&program, &config, request.timeout, MAX_BODY)
    }

    fn post_local(&self, request: &LocalPost<'_>) -> Result<Response, String> {
        let program = curl_path().ok_or_else(|| "curl is not installed".to_owned())?;
        let config = local_config_text(request)?;
        run(&program, &config, request.timeout, MAX_BODY)
    }

    fn local_listeners(&self, port: u16) -> Vec<u32> {
        yardmaster_core::Discovery::tcp_listener_pids(port).unwrap_or_default()
    }
}

/// A header value curl's config syntax can carry without escaping: printable ASCII
/// without quotes or backslashes. Tokens and cookies are checked before this too.
pub(crate) fn header_ok(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| (0x20..0x7f).contains(&b) && b != b'"' && b != b'\\')
}

fn config_text(request: &Request<'_>) -> Result<String, String> {
    config_text_capped(request, MAX_BODY)
}

fn config_text_capped(request: &Request<'_>, max_body: u64) -> Result<String, String> {
    if !request.url.starts_with("https://") || !header_ok(request.url) {
        return Err("refused an unexpected address".to_owned());
    }
    let mut text = String::new();
    let _ = writeln!(text, "url = \"{}\"", request.url);
    text.push_str("silent\nshow-error\n");
    text.push_str("proto = \"=https\"\n");
    let _ = writeln!(text, "max-time = {}", request.timeout.as_secs().max(1));
    let _ = writeln!(text, "max-filesize = {max_body}");
    for (name, value) in &request.headers {
        if !header_ok(value) {
            return Err(format!("refused an unexpected {name} value"));
        }
        let _ = writeln!(text, "header = \"{name}: {value}\"");
    }
    // The status, Retry-After, and Cloudflare's marker after the body, tab-delimited
    // so HTTP-date Retry-After values do not split into spurious numbers. `%header{}`
    // needs curl 7.84; an older curl leaves it empty or literal, which parses as none.
    let _ = writeln!(
        text,
        "write-out = \"{}%{{http_code}}\\t%header{{retry-after}}\\t%header{{cf-mitigated}}\"",
        STATUS_MARK.replace('\n', "\\n")
    );
    Ok(text)
}

fn local_config_text(request: &LocalPost<'_>) -> Result<String, String> {
    let path_ok = request.path.starts_with('/')
        && request
            .path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'));
    if !path_ok || request.port == 0 {
        return Err("refused an unexpected address".to_owned());
    }
    let body = body_line(request.body)?;
    let scheme = if request.tls { "https" } else { "http" };
    let mut text = String::new();
    let _ = writeln!(
        text,
        "url = \"{scheme}://127.0.0.1:{}{}\"",
        request.port, request.path
    );
    text.push_str("silent\nshow-error\n");
    let _ = writeln!(text, "proto = \"={scheme}\"");
    // Never through a proxy from the environment: the request stays on this machine.
    text.push_str("noproxy = \"*\"\n");
    if request.tls {
        text.push_str("insecure\n");
    }
    let _ = writeln!(text, "max-time = {}", request.timeout.as_secs().max(1));
    let _ = writeln!(text, "max-filesize = {MAX_BODY}");
    for (name, value) in &request.headers {
        if !header_ok(value) {
            return Err(format!("refused an unexpected {name} value"));
        }
        let _ = writeln!(text, "header = \"{name}: {value}\"");
    }
    text.push_str(&body);
    let _ = writeln!(
        text,
        "write-out = \"{}%{{http_code}}\\t%header{{retry-after}}\\t%header{{cf-mitigated}}\"",
        STATUS_MARK.replace('\n', "\\n")
    );
    Ok(text)
}

/// The `data-binary` line for a request body: it goes in a quoted config string, `\`
/// and `"` escaped, nothing else outside printable ASCII.
fn body_line(body: &str) -> Result<String, String> {
    if !body.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return Err("refused an unexpected request body".to_owned());
    }
    let body = body.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!("data-binary = \"{body}\"\n"))
}

fn run(program: &Path, config: &str, timeout: Duration, max_body: u64) -> Result<Response, String> {
    let mut cmd = Command::new(program);
    cmd.args(["-q", "--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    yardmaster_core::no_console_window(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("could not start curl ({e})"))?;
    if let Some(mut stdin) = child.stdin.take() {
        if let Err(e) = stdin.write_all(config.as_bytes()) {
            drop(stdin);
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("could not talk to curl ({e})"));
        }
    }
    let out = read_pipe(child.stdout.take(), max_body + 4096);
    let err = read_pipe(child.stderr.take(), 4096);
    // curl stops itself at max-time; this only catches a curl that hangs past it.
    let deadline = Instant::now() + timeout + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                // Our own child, ended by handle (CLAUDE.md: the one exception to kill).
                let _ = child.kill();
                let _ = child.wait();
                return Err("the request timed out".to_owned());
            }
        }
    }
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    parse_output(&stdout).ok_or_else(|| {
        let message = String::from_utf8_lossy(&stderr);
        let line = message.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        if line.is_empty() {
            "no answer".to_owned()
        } else {
            // curl's own message (`Could not resolve host: …`); it never echoes headers.
            line.trim()
                .trim_start_matches("curl: ")
                .chars()
                .take(160)
                .collect()
        }
    })
}

fn read_pipe<R: Read + Send + 'static>(
    pipe: Option<R>,
    limit: u64,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = pipe {
            let _ = pipe.take(limit).read_to_end(&mut buf);
        }
        buf
    })
}

/// Body and status from curl's output; `None` when the status is missing or `000`
/// (no response at all).
fn parse_output(stdout: &[u8]) -> Option<Response> {
    let mark = STATUS_MARK.as_bytes();
    let at = stdout.windows(mark.len()).rposition(|w| w == mark)?;
    let tail = String::from_utf8_lossy(&stdout[at + mark.len()..]);
    let mut fields = tail.split('\t');
    let status: u16 = fields.next()?.trim().parse().ok()?;
    if status == 0 {
        return None;
    }
    let retry_after_secs = fields.next().and_then(|f| f.trim().parse::<u64>().ok());
    let cf_mitigated = fields
        .next()
        .is_some_and(|f| f.trim().eq_ignore_ascii_case("challenge"));
    Some(Response {
        status,
        retry_after_secs,
        cf_mitigated,
        body: stdout[..at].to_vec(),
    })
}

/// The system curl: its fixed install path first (a `PATH` entry could shadow it),
/// then `PATH`.
pub(crate) fn curl_path_in(home: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let system = std::env::var_os("SystemRoot")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
            .join("System32")
            .join("curl.exe");
        if system.is_file() {
            return Some(system);
        }
    }
    #[cfg(unix)]
    {
        let system = PathBuf::from("/usr/bin/curl");
        if system.is_file() {
            return Some(system);
        }
    }
    crate::write::cli::find("curl", home)
}

fn curl_path() -> Option<PathBuf> {
    let home = crate::paths::home().unwrap_or_default();
    curl_path_in(&home)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_with_quotes_or_newlines_are_refused() {
        assert!(header_ok("Bearer abc.DEF-123_~+/="));
        assert!(!header_ok("a\"b"));
        assert!(!header_ok("a\nheader = \"x\""));
        assert!(!header_ok("a\\b"));
        assert!(!header_ok(""));
        let request = Request {
            url: "https://example.com/x",
            headers: vec![(
                "Authorization",
                "Bearer a\"\nurl = \"http://evil".to_owned(),
            )],
            timeout: Duration::from_secs(5),
        };
        assert!(config_text(&request).is_err());
        let plain = Request {
            url: "http://example.com/x",
            headers: Vec::new(),
            timeout: Duration::from_secs(5),
        };
        assert!(config_text(&plain).is_err());
    }

    #[test]
    fn config_puts_headers_in_the_text_not_on_argv() {
        let request = Request {
            url: "https://api.example.com/usage",
            headers: vec![("Authorization", "Bearer t0k3n".to_owned())],
            timeout: Duration::from_secs(30),
        };
        let text = config_text(&request).unwrap();
        assert!(text.contains("url = \"https://api.example.com/usage\"\n"));
        assert!(text.contains("header = \"Authorization: Bearer t0k3n\"\n"));
        assert!(text.contains("proto = \"=https\"\n"));
        assert!(text.contains("max-time = 30\n"));
        assert!(text.contains("write-out = \"\\n@@yardmaster-status@@ %{http_code}"));
        assert!(text.contains(&format!("max-filesize = {MAX_BODY}\n")));
        let big = config_text_capped(&request, 32 * 1024 * 1024).unwrap();
        assert!(big.contains("max-filesize = 33554432\n"));
        assert!(big.contains("proto = \"=https\"\n"));
    }

    #[test]
    fn a_local_post_stays_on_loopback_and_escapes_its_body() {
        let post = |path: &'static str, body: &'static str, tls: bool| LocalPost {
            port: 51902,
            path,
            headers: vec![("X-Codeium-Csrf-Token", "abc-123".to_owned())],
            body,
            timeout: Duration::from_secs(5),
            tls,
        };
        let text =
            local_config_text(&post("/svc.Service/Method", r#"{"a":"b\c"}"#, false)).unwrap();
        assert!(text.contains("url = \"http://127.0.0.1:51902/svc.Service/Method\"\n"));
        assert!(text.contains("proto = \"=http\"\n"));
        assert!(text.contains("noproxy = \"*\"\n"));
        assert!(!text.contains("insecure"));
        assert!(text.contains(r#"data-binary = "{\"a\":\"b\\c\"}""#));
        assert!(text.contains("header = \"X-Codeium-Csrf-Token: abc-123\"\n"));
        let tls = local_config_text(&post("/m", "{}", true)).unwrap();
        assert!(tls.contains("url = \"https://127.0.0.1:51902/m\""));
        assert!(tls.contains("proto = \"=https\"\ninsecure") || tls.contains("insecure\n"));
        for bad in ["/a b", "x/y", "/@evil.com", "/a?b"] {
            assert!(local_config_text(&post(bad, "{}", false)).is_err(), "{bad}");
        }
        assert!(local_config_text(&post("/m", "{\n}", false)).is_err());
        let mut zero = post("/m", "{}", false);
        zero.port = 0;
        assert!(local_config_text(&zero).is_err());
    }

    #[test]
    fn output_splits_into_body_and_status() {
        let out = b"{\"a\":1}\n@@yardmaster-status@@ 429\t120\t";
        let r = parse_output(out).unwrap();
        assert_eq!(r.status, 429);
        assert_eq!(r.retry_after_secs, Some(120));
        assert!(!r.cf_mitigated);
        assert_eq!(r.body, b"{\"a\":1}");
        let r = parse_output(b"<html>\n@@yardmaster-status@@ 403\t\tchallenge").unwrap();
        assert!(r.cf_mitigated);
        assert_eq!(r.retry_after_secs, None);
        // An HTTP-date Retry-After must not misparse the day number as seconds.
        let r =
            parse_output(b"x\n@@yardmaster-status@@ 429\tWed, 21 Oct 2026 07:28:00 GMT\t").unwrap();
        assert_eq!(r.status, 429);
        assert_eq!(r.retry_after_secs, None);
        // An old curl prints the unknown variable literally: no Retry-After.
        let r = parse_output(b"x\n@@yardmaster-status@@ 200\t%header{retry-after}\t").unwrap();
        assert_eq!((r.status, r.retry_after_secs), (200, None));
        assert!(parse_output(b"\n@@yardmaster-status@@ 000\t\t").is_none());
        assert!(parse_output(b"nothing").is_none());
    }
}
