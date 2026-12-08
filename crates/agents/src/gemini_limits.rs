//! Gemini's plan quota, from the two places that report it (CodexBar, MIT, ideas only:
//! `AntigravityStatusProbe.swift`, `AntigravityQuotaSummaryParser.swift`,
//! `gemini-web.ts`; no code copied). Neither keeps the quota on disk, so each is asked,
//! and only when the user turns it on in Settings (both off by default):
//!
//! | Source | What it reports | Credential |
//! |---|---|---|
//! | Local | the agent quota of Google's Gemini app (Antigravity): a 5-hour and a weekly window for Gemini models and for Claude + GPT | the CSRF token in the app's own `hub_<port>.json`, sent only to `127.0.0.1` |
//! | Web | the Gemini app's chat quota (gemini.google.com/usage): a 5-hour and a weekly window | a gemini.google.com `Cookie` header the user pasted |
//! | CLI | the same agent quota as Local, while the Gemini app is closed | none of ours: `agy` (shipped inside the Gemini app) uses its own sign-in ([`crate::gemini_agy`]) |
//!
//! **Local.** While the Gemini app runs, its agent server writes
//! `~/.gemini/antigravity/daemon/hub_<port>.json` (mode 0600: `httpPort`, `httpsPort`,
//! `csrfToken`, `pid`, `lsVersion`) and deletes it on exit. Yardmaster reads the newest
//! such file and POSTs `RetrieveUserQuotaSummary` (`{"forceRefresh":true}`), then
//! `GetUserStatus` for the plan name, as Connect JSON to
//! `http://127.0.0.1:<httpPort>/exa.language_server_pb.LanguageServerService/…`, falling
//! back to `https://127.0.0.1:<httpsPort>` with the server's self-signed certificate
//! accepted (loopback only). Each bucket's `remainingFraction` becomes a window's use
//! (`100 − 100 × fraction`); a disabled bucket or one without a fraction is left out,
//! and so is one that is untouched with no reset time: the server lists the Claude +
//! GPT group for every account, and a plan without those models gets it full with no
//! window running (a group the plan has, unused, carries a reset time). The e-mail
//! address in `GetUserStatus` is never read.
//!
//! **CLI.** With the app closed there is no agent server; `agy -p /usage --output-format
//! json` prints the same groups (snake case) and they become the same windows.
//!
//! **Web.** One `GET` of gemini.google.com's persisted `UsagePageQuery` with the pasted
//! cookie; the answer (after the `)]}'` guard) carries `getUsageInfo.pools[]` of
//! `GXU_FIVE_HOURLY` and `GXU_WEEKLY` with `percentageUsed` as a fraction.
//!
//! Both land in one reading, `limits/gemini.json`, shown as one "Gemini" card: the
//! local windows scoped by model group, the web ones as [`APP_SCOPE`]. A source that
//! fails or is not asked keeps its last windows; [`keep_sources`] drops those of a
//! source turned off.
//!
//! Rules (CLAUDE.md, "Gemini limits"): the CSRF token and the cookie travel only on
//! stdin to `curl`, the token only to `127.0.0.1` and the cookie only to
//! gemini.google.com; neither is logged, returned to a client, or written anywhere but
//! the cookie's own file (0600, atomic). No browser cookie store is read. A 429 holds
//! the web source for `Retry-After` or five minutes.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

#[cfg(test)]
use crate::claude_limits::http::Response;
use crate::claude_limits::http::{header_ok, Curl, Http, LocalPost, Request};
use crate::gemini_agy::{AgyFailure, AgyOutcome, AgyRunner, RealAgy};
use crate::model::{LimitSource, RateLimits, RateWindow};
use crate::quota::write_limits;

/// The Connect service the Gemini app's agent server answers on.
const SERVICE: &str = "/exa.language_server_pb.LanguageServerService/";
const QUOTA_BODY: &str = r#"{"forceRefresh":true}"#;
const STATUS_BODY: &str = r#"{"metadata":{"ideName":"antigravity","extensionName":"antigravity","ideVersion":"unknown","locale":"en"}}"#;
const LOCAL_TIMEOUT: Duration = Duration::from_secs(8);
const STATUS_TIMEOUT: Duration = Duration::from_secs(3);
/// gemini.google.com's persisted usage-page query, its two parameters URL-encoded.
const USAGE_URL: &str = "https://gemini.google.com/_/BardChatUi/graphql/schemas/GEMINI_WEB_GRAPHQL/executeQuery?query_signature=2%2FdWbCvkVB0X16r9NPnxifeOAAqdCqMf0xeWvau9yPy7g%3D&variables=%7B%22g1Request%22%3A%7B%22entrypoints%22%3A%5B%22GEMINI_USAGE_SETTINGS_UPGRADE_BANNER%22%5D%7D%2C%22workspaceRequest%22%3A%7B%22recommendationsForSurfaceRequests%22%3A%5B%5D%7D%7D";
const WEB_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a 429 holds the web source when no `Retry-After` came.
const RATE_LIMIT_HOLD_MS: u64 = 5 * 60 * 1000;
/// The longest a `Retry-After` may hold it.
const RATE_LIMIT_MAX_MS: u64 = 60 * 60 * 1000;
/// The most a hub file may weigh.
const HUB_MAX_BYTES: u64 = 4096;
/// The most a stored reading may weigh when read back.
const STORED_MAX_BYTES: u64 = 64 * 1024;
/// The longest cookie header accepted.
const MAX_COOKIE: usize = 16 * 1024;
const FIVE_HOURS: u64 = 300;
const WEEK: u64 = 7 * 24 * 60;
/// The longest plan or scope name kept.
const MAX_NAME: usize = 40;

/// The scope of the windows gemini.google.com reports: the Gemini app's own chat quota.
pub const APP_SCOPE: &str = "Gemini app";
/// The scope of the local Gemini-models group.
const GEMINI_SCOPE: &str = "Gemini models";
/// The scope of the local Claude and GPT group.
const THIRD_PARTY_SCOPE: &str = "Claude + GPT";

/// Internal marker for "no hub file": the app is closed. A normal state, filtered out
/// before a report is built, so no client ever shows it.
const NOT_RUNNING: &str = "no hub file";
const SIGNED_OUT: &str =
    "gemini.google.com says this cookie is signed out. Paste a fresh one in Settings.";

/// Where the last Gemini reading is kept: `limits/gemini.json` under Yardmaster's data
/// directory.
#[must_use]
pub fn gemini_limits_path(data_dir: &Path) -> PathBuf {
    data_dir.join("limits").join("gemini.json")
}

/// Where a pasted gemini.google.com cookie is kept: `secrets/gemini-cookie` under
/// Yardmaster's data directory, readable by the user only.
#[must_use]
pub fn cookie_path(data_dir: &Path) -> PathBuf {
    data_dir.join("secrets").join("gemini-cookie")
}

/// The folder the Gemini app's agent server announces itself in, under Antigravity's
/// data directory ([`crate::paths::antigravity_root`]): `daemon/`.
#[must_use]
pub fn hub_dir(antigravity_root: &Path) -> PathBuf {
    antigravity_root.join("daemon")
}

/// True when a hub file is there, so the Gemini app's agent server is (or was last
/// seen) running. The file is not opened.
#[must_use]
pub fn app_running(hub_dir: &Path) -> bool {
    !hub_files(hub_dir).is_empty()
}

/// One ask for a reading.
#[derive(Debug, Clone)]
pub struct GeminiRequest {
    /// Ask the Gemini app's local agent server.
    pub local: bool,
    /// Run `agy -p /usage` when the local server did not answer (or was not asked).
    pub cli: bool,
    /// The `agy` binary ([`crate::gemini_agy::find_agy`]), when there is one.
    pub agy: Option<PathBuf>,
    /// Ask gemini.google.com with the saved cookie.
    pub web: bool,
    /// Yardmaster's data directory (`yardmaster_core::data_dir()`).
    pub data_dir: PathBuf,
    /// [`hub_dir`], when Antigravity's folder is known.
    pub hub_dir: Option<PathBuf>,
    /// Now, milliseconds since the Unix epoch.
    pub now_ms: u64,
}

/// Why `agy` could not read the quota in a way the user can fix: the Limits row offers
/// a short "Connect CLI" guide for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CliSetup {
    /// No `agy` was found (it ships inside the Gemini app).
    Missing,
    /// `agy` is there but not signed in.
    SignedOut,
}

/// Why `agy` gave nothing.
#[derive(Debug)]
enum CliFailure {
    Setup(CliSetup),
    Other(String),
}

impl CliFailure {
    /// A sentence for the reading's error slot (kept off the report for a setup).
    fn text(&self) -> String {
        match self {
            Self::Setup(CliSetup::Missing) => "agy was not found.".to_owned(),
            Self::Setup(CliSetup::SignedOut) => "agy is not signed in.".to_owned(),
            Self::Other(why) => why.clone(),
        }
    }
}

/// The outcome of [`GeminiLimitsFetcher::fetch`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GeminiReport {
    /// The reading as stored now (fresh windows from the sources that answered, the
    /// last ones from those that did not), when there is one.
    pub reading: Option<RateLimits>,
    /// Why the local source gave nothing new, as a sentence; `None` when it answered
    /// or is off.
    pub local_error: Option<String>,
    /// Why the web source gave nothing new; `None` when it answered or is off.
    pub web_error: Option<String>,
    /// Why `agy` gave nothing new; `None` when it answered, is off, or was not needed.
    pub cli_error: Option<String>,
    /// Set when `agy` was asked and could not answer because it is missing or signed
    /// out; `None` when it (or the app) answered, was not asked, or failed otherwise
    /// (that goes to `cli_error`).
    pub cli_setup: Option<CliSetup>,
}

/// Keeps a 429 hold on the web source between fetches. Lives as long as the app.
#[derive(Debug, Default)]
pub struct GeminiLimitsFetcher {
    hold_until_ms: Option<u64>,
}

/// What one source gave: its windows and the plan name it reported.
#[derive(Debug)]
struct Answer {
    windows: Vec<RateWindow>,
    plan: Option<String>,
}

impl GeminiLimitsFetcher {
    /// A fetcher with no hold.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask the sources `request` turns on, store the merged reading, and say what
    /// happened.
    pub fn fetch(&mut self, request: &GeminiRequest) -> GeminiReport {
        self.fetch_with(&Curl, &RealAgy, request)
    }

    pub(crate) fn fetch_with(
        &mut self,
        http: &dyn Http,
        agy: &dyn AgyRunner,
        req: &GeminiRequest,
    ) -> GeminiReport {
        // The app being closed is a normal state, never an error: only a failure of a
        // running app's server is reported.
        let local = req
            .local
            .then(|| match req.hub_dir.as_deref() {
                Some(dir) => read_hub(dir).and_then(|hub| fetch_local(http, &hub)),
                None => Err(NOT_RUNNING.to_owned()),
            })
            .filter(|r| r.as_ref().err().is_none_or(|e| e != NOT_RUNNING));
        let local_ok = matches!(local, Some(Ok(_)));
        let cli = (req.cli && !local_ok).then(|| match req.agy.as_deref() {
            Some(path) => fetch_cli(agy, path, &crate::gemini_agy::probe_dir(&req.data_dir)),
            None => Err(CliFailure::Setup(CliSetup::Missing)),
        });
        let web = req.web.then(|| match read_cookie(&req.data_dir) {
            Some(cookie) => self.fetch_web(http, &cookie, req.now_ms),
            None => Err("No gemini.google.com cookie is saved. Paste one in Settings.".to_owned()),
        });
        let (cli_setup, cli_error) = match &cli {
            Some(Err(CliFailure::Setup(setup))) => (Some(*setup), None),
            Some(Err(CliFailure::Other(why))) => (None, Some(why.clone())),
            _ => (None, None),
        };
        // The app's agent server and agy report the same quota: whichever answered.
        let (agent, agent_source, local_error) = match (local, cli) {
            (Some(Ok(a)), _) => (Some(Ok(a)), LimitSource::Oauth, None),
            (local, Some(Ok(a))) => (Some(Ok(a)), LimitSource::Cli, local.and_then(Result::err)),
            (Some(Err(l)), Some(Err(c))) => (Some(Err(c.text())), LimitSource::Cli, Some(l)),
            (Some(Err(l)), None) => (Some(Err(l.clone())), LimitSource::Oauth, Some(l)),
            (None, Some(Err(c))) => (Some(Err(c.text())), LimitSource::Cli, None),
            (None, None) => (None, LimitSource::Oauth, None),
        };
        let previous = gemini_limits(&req.data_dir);
        let (reading, _, web_error) =
            merge(previous.as_ref(), agent, agent_source, web, req.now_ms);
        let path = gemini_limits_path(&req.data_dir);
        let stored = match &reading {
            Some(r) => write_limits(&path, r).map_err(|e| e.to_string()),
            None => remove(&path),
        };
        if let Err(e) = stored {
            let why = format!("could not store the reading ({e})");
            return GeminiReport {
                reading: None,
                local_error: req.local.then(|| why.clone()),
                web_error: req.web.then(|| why.clone()),
                cli_error: req.cli.then_some(why),
                cli_setup: None,
            };
        }
        GeminiReport {
            reading,
            local_error,
            web_error,
            cli_error,
            cli_setup,
        }
    }

    fn fetch_web(&mut self, http: &dyn Http, cookie: &str, now_ms: u64) -> Result<Answer, String> {
        if let Some(until) = self.hold_until_ms.filter(|u| *u > now_ms) {
            let minutes = (until - now_ms).div_ceil(60_000);
            return Err(format!(
                "gemini.google.com asked to slow down; Yardmaster waits {minutes} more min."
            ));
        }
        let response = http.get(&Request {
            url: USAGE_URL,
            headers: vec![
                ("Cookie", cookie.to_owned()),
                ("Accept", "application/json".to_owned()),
                ("Referer", "https://gemini.google.com/usage".to_owned()),
            ],
            timeout: WEB_TIMEOUT,
        })?;
        if response.status == 429 {
            let hold = response
                .retry_after_secs
                .map_or(RATE_LIMIT_HOLD_MS, |s| s.saturating_mul(1000))
                .clamp(60_000, RATE_LIMIT_MAX_MS);
            self.hold_until_ms = Some(now_ms + hold);
            return Err(format!(
                "gemini.google.com asked to slow down; Yardmaster waits {} min.",
                hold.div_ceil(60_000)
            ));
        }
        self.hold_until_ms = None;
        match response.status {
            200 => parse_usage_page(&response.body),
            401 | 403 => Err(SIGNED_OUT.to_owned()),
            s if s >= 500 => Err(format!(
                "gemini.google.com is not answering right now (HTTP {s})."
            )),
            s => Err(format!("gemini.google.com answered HTTP {s}.")),
        }
    }
}

/// The new reading from the previous one and what each turned-on source gave
/// (`None`: not asked this time). `local` is the agent quota from the app's server or
/// from agy, `local_source` which of them (`Oauth` or `Cli`). A source that failed or
/// was not asked keeps its previous windows. Returns the reading and each source's
/// error.
fn merge(
    previous: Option<&RateLimits>,
    local: Option<Result<Answer, String>>,
    local_source: LimitSource,
    web: Option<Result<Answer, String>>,
    now_ms: u64,
) -> (Option<RateLimits>, Option<String>, Option<String>) {
    let (old_local, old_web): (Vec<RateWindow>, Vec<RateWindow>) = previous
        .map(|p| p.windows.clone())
        .unwrap_or_default()
        .into_iter()
        .partition(|w| w.scope.as_deref() != Some(APP_SCOPE));
    let mut fresh = false;
    let local_fresh = matches!(local, Some(Ok(_)));
    let mut plans: Vec<Option<String>> = Vec::new();
    let mut part = |result: Option<Result<Answer, String>>, old: Vec<RateWindow>| match result {
        // Not asked this time: its last windows stay (turning a source off goes
        // through `keep_sources`).
        None => (old, None),
        Some(Ok(answer)) => {
            fresh = true;
            plans.push(answer.plan);
            (answer.windows, None)
        }
        Some(Err(why)) => (old, Some(why)),
    };
    let (local_windows, local_error) = part(local, old_local);
    let (web_windows, web_error) = part(web, old_web);
    let source = if local_windows.is_empty() {
        LimitSource::Web
    } else if local_fresh {
        local_source
    } else {
        // Kept windows keep the source that read them.
        previous
            .and_then(|p| p.source)
            .filter(|s| *s == LimitSource::Cli)
            .unwrap_or(LimitSource::Oauth)
    };
    let mut windows = local_windows;
    windows.extend(web_windows);
    if windows.is_empty() {
        return (None, local_error, web_error);
    }
    let previous_plan = previous.and_then(|p| p.plan.clone());
    let reading = RateLimits {
        at_ms: if fresh {
            now_ms
        } else {
            previous.map_or(now_ms, |p| p.at_ms)
        },
        // The local server names the tier ("Google AI Pro"); the web page only says Pro.
        plan: plans.into_iter().flatten().next().or(previous_plan),
        windows,
        source: Some(source),
        resets: None,
    };
    (Some(reading), local_error, web_error)
}

/// What the hub file says: where the agent server listens and its CSRF token. The
/// token is never printed.
struct Hub {
    /// The app's process. A port is asked only while this process listens on it, so a
    /// stale file never sends the token to whatever took the port since.
    pid: u32,
    http_port: Option<u16>,
    https_port: Option<u16>,
    csrf: String,
}

/// `hub_<digits>.json` files in `dir`.
fn hub_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix("hub_"))
                .and_then(|n| n.strip_suffix(".json"))
                .is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
        })
        .filter(|p| p.is_file())
        .collect()
}

/// The newest hub file in `dir`, read and checked: a pid, at least one port in 1–65535,
/// and a token of 8–256 letters, digits, `-`, and `_`.
fn read_hub(dir: &Path) -> Result<Hub, String> {
    let newest = hub_files(dir)
        .into_iter()
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, p)| p)
        .ok_or_else(|| NOT_RUNNING.to_owned())?;
    let unreadable =
        || "The Gemini app's server file is not in a form Yardmaster reads.".to_owned();
    let file = std::fs::File::open(&newest).map_err(|_| NOT_RUNNING.to_owned())?;
    let mut buf = Vec::new();
    file.take(HUB_MAX_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|_| unreadable())?;
    if buf.len() as u64 > HUB_MAX_BYTES {
        return Err(unreadable());
    }
    let v: Value = serde_json::from_slice(&buf).map_err(|_| unreadable())?;
    let port = |key: &str| {
        v.get(key)
            .and_then(Value::as_u64)
            .and_then(|p| u16::try_from(p).ok())
            .filter(|p| *p > 0)
    };
    let csrf = v
        .get("csrfToken")
        .and_then(Value::as_str)
        .filter(|t| {
            (8..=256).contains(&t.len())
                && t.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        .ok_or_else(unreadable)?
        .to_owned();
    let pid = v
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|p| u32::try_from(p).ok())
        .filter(|p| *p > 0)
        .ok_or_else(unreadable)?;
    let hub = Hub {
        pid,
        http_port: port("httpPort"),
        https_port: port("httpsPort"),
        csrf,
    };
    if hub.http_port.is_none() && hub.https_port.is_none() {
        return Err(unreadable());
    }
    Ok(hub)
}

/// Ask the agent server for its quota summary (plain HTTP first, then HTTPS), then
/// for the plan name on the endpoint that answered.
fn fetch_local(http: &dyn Http, hub: &Hub) -> Result<Answer, String> {
    let endpoints = [(hub.http_port, false), (hub.https_port, true)];
    let mut last_error = NOT_RUNNING.to_owned();
    for (port, tls) in endpoints {
        let Some(port) = port else { continue };
        // Only the app's own process gets the token. A port it no longer holds means
        // the file is stale: the app is closed, which is not an error.
        if !http.local_listeners(port).contains(&hub.pid) {
            continue;
        }
        let ask = |method: &str, body: &'static str, timeout: Duration| {
            let path = format!("{SERVICE}{method}");
            http.post_local(&LocalPost {
                port,
                path: &path,
                headers: vec![
                    ("Content-Type", "application/json".to_owned()),
                    ("Connect-Protocol-Version", "1".to_owned()),
                    ("X-Codeium-Csrf-Token", hub.csrf.clone()),
                ],
                body,
                timeout,
                tls,
            })
        };
        let response = match ask("RetrieveUserQuotaSummary", QUOTA_BODY, LOCAL_TIMEOUT) {
            Ok(r) => r,
            Err(why) => {
                last_error = format!("Could not reach the Gemini app ({why}).");
                continue;
            }
        };
        match response.status {
            200 => {}
            404 => {
                return Err("This version of the Gemini app does not report its quota.".to_owned())
            }
            401 | 403 => {
                last_error = format!(
                    "The Gemini app turned the request down (HTTP {}). Restart the app and try again.",
                    response.status
                );
                continue;
            }
            s => {
                last_error = format!("The Gemini app answered HTTP {s}.");
                continue;
            }
        }
        let windows = parse_quota_summary(&response.body)?;
        let plan = ask("GetUserStatus", STATUS_BODY, STATUS_TIMEOUT)
            .ok()
            .filter(|r| r.status == 200)
            .and_then(|r| parse_plan(&r.body));
        return Ok(Answer { windows, plan });
    }
    Err(last_error)
}

/// `RetrieveUserQuotaSummary` as windows: every bucket with a remaining fraction that
/// is not disabled, scoped by its group, Gemini models first, the 5-hour window before
/// the weekly one.
fn parse_quota_summary(json: &[u8]) -> Result<Vec<RateWindow>, String> {
    let drift = || "The Gemini app answered with something other than its quota.".to_owned();
    let v: Value = serde_json::from_slice(json).map_err(|_| drift())?;
    if !code_ok(&v) {
        return Err(drift());
    }
    let root = v.get("response").or_else(|| v.get("summary")).unwrap_or(&v);
    let groups = root
        .get("groups")
        .and_then(Value::as_array)
        .ok_or_else(drift)?;
    windows_from_groups(groups)
        .ok_or_else(|| "The Gemini app reported no quota for this account.".to_owned())
}

/// Ask `agy` for its usage report and read its groups as windows.
fn fetch_cli(runner: &dyn AgyRunner, agy: &Path, probe_dir: &Path) -> Result<Answer, CliFailure> {
    let out = match runner.run(agy, probe_dir) {
        AgyOutcome::Output(out) => out,
        AgyOutcome::Failed(why) => return Err(CliFailure::Other(why)),
    };
    let groups = crate::gemini_agy::report_groups(&out).map_err(|e| match e {
        AgyFailure::SignedOut => CliFailure::Setup(CliSetup::SignedOut),
        AgyFailure::Other(why) => CliFailure::Other(why),
    })?;
    let windows = windows_from_groups(&groups)
        .ok_or_else(|| CliFailure::Other("agy reported no quota for this account.".to_owned()))?;
    Ok(Answer {
        windows,
        plan: None,
    })
}

/// Quota groups (the app server's camel case or agy's snake case) as windows: every
/// bucket with a remaining fraction that is not disabled and is on the plan, scoped by
/// its group, Gemini models first, the 5-hour window before the weekly one. `None`
/// when no bucket is left.
fn windows_from_groups(groups: &[Value]) -> Option<Vec<RateWindow>> {
    let mut found: Vec<(u8, u8, RateWindow)> = Vec::new();
    for group in groups {
        let name = text(group, &["displayName", "name"]).unwrap_or_default();
        let Some((rank, scope)) = group_scope(&name) else {
            continue;
        };
        for bucket in group
            .get("buckets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if bucket.get("disabled").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let Some(fraction) = remaining_fraction(bucket) else {
                continue;
            };
            let resets_at_ms = bucket
                .get("resetTime")
                .or_else(|| bucket.get("reset_time"))
                .and_then(time_ms);
            // Full, with no window running: not on this plan (see the module notes).
            if fraction >= 1.0 && resets_at_ms.is_none() {
                continue;
            }
            let id = text(bucket, &["bucketId", "id"]).unwrap_or_default();
            let label = text(bucket, &["window", "displayName", "name"]).unwrap_or_default();
            let minutes = bucket_minutes(&id).or_else(|| bucket_minutes(&label));
            let order = match minutes {
                Some(FIVE_HOURS) => 0,
                Some(_) => 1,
                None => 2,
            };
            found.push((
                rank,
                order,
                RateWindow {
                    used_percent: 100.0 - (fraction * 100.0).clamp(0.0, 100.0),
                    window_minutes: minutes,
                    resets_at_ms,
                    scope: Some(scope.clone()),
                },
            ));
        }
    }
    if found.is_empty() {
        return None;
    }
    found.sort_by_key(|f| (f.0, f.1));
    Some(found.into_iter().map(|(_, _, w)| w).collect())
}

/// A Connect answer's `code`, when present, says OK.
fn code_ok(v: &Value) -> bool {
    match v.get("code") {
        None | Some(Value::Null) => true,
        Some(Value::Number(n)) => n.as_i64() == Some(0),
        Some(Value::String(s)) => matches!(s.to_ascii_lowercase().as_str(), "0" | "ok" | "success"),
        Some(_) => false,
    }
}

/// The first of `keys` that holds a non-blank string.
fn text(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| v.get(*k).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// A bucket's remaining fraction: `remaining.remainingFraction`, the one-of form
/// `remaining: {case: "remainingFraction", value}`, or `remainingFraction` itself.
fn remaining_fraction(bucket: &Value) -> Option<f64> {
    let remaining = bucket.get("remaining");
    let oneof = remaining
        .filter(|r| r.get("case").and_then(Value::as_str) == Some("remainingFraction"))
        .and_then(|r| r.get("value"));
    remaining
        .and_then(|r| r.get("remainingFraction"))
        .or(oneof)
        .or_else(|| bucket.get("remainingFraction"))
        .or_else(|| bucket.get("remaining_fraction"))
        .and_then(Value::as_f64)
        .filter(|f| f.is_finite())
}

/// A group's rank and scope: Gemini models, then Claude and GPT, then any other named
/// group (a model of its own, "Gemini 4 Argon"), under its own name.
fn group_scope(name: &str) -> Option<(u8, String)> {
    let lower = name.to_ascii_lowercase();
    if lower.contains("gemini") && !lower.bytes().any(|b| b.is_ascii_digit()) {
        return Some((0, GEMINI_SCOPE.to_owned()));
    }
    if lower.contains("claude") || lower.contains("gpt") {
        return Some((1, THIRD_PARTY_SCOPE.to_owned()));
    }
    clean_name(name).map(|n| (2, n))
}

/// The window length a bucket id or label names: 5 hours (`gemini-5h`, `Five Hour
/// Limit`, `session`) or a week (`3p-weekly`, `Weekly Limit`).
fn bucket_minutes(label: &str) -> Option<u64> {
    let l = label.trim().to_ascii_lowercase().replace('_', "-");
    let five = ["5h", "5-hour", "five hour", "five-hour", "session"];
    if five.iter().any(|w| l.contains(w)) {
        Some(FIVE_HOURS)
    } else if l.contains("weekly") || l.contains("week") {
        Some(WEEK)
    } else {
        None
    }
}

/// An ISO-8601 time, or epoch seconds as a number or a string, in milliseconds.
fn time_ms(v: &Value) -> Option<u64> {
    let ms = if let Some(s) = v.as_str() {
        if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s.trim()) {
            u64::try_from(t.timestamp_millis()).ok()
        } else {
            s.trim()
                .parse::<u64>()
                .ok()
                .map(|secs| secs.saturating_mul(1000))
        }
    } else {
        v.as_u64().map(|secs| secs.saturating_mul(1000))
    };
    // agy sends the epoch (0, or 1970-01-01) for a bucket with no window running.
    ms.filter(|ms| *ms > 0)
}

/// `GetUserStatus`: the tier's name ("Google AI Pro"). Nothing else is read; the
/// e-mail address in the same answer is not.
fn parse_plan(json: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(json).ok()?;
    let status = v.get("userStatus")?;
    status
        .get("userTier")
        .and_then(|t| text(t, &["name"]))
        .or_else(|| {
            status
                .get("planStatus")
                .and_then(|p| p.get("planInfo"))
                .and_then(|p| text(p, &["planDisplayName", "displayName", "planName"]))
        })
        .and_then(|n| clean_name(&n))
}

/// A name fit to show: printable ASCII, letters first, at most [`MAX_NAME`]
/// characters.
fn clean_name(name: &str) -> Option<String> {
    let name = name.trim();
    let ok = !name.is_empty()
        && name.len() <= MAX_NAME
        && name.bytes().all(|b| (0x20..0x7f).contains(&b))
        && name.bytes().any(|b| b.is_ascii_alphabetic());
    ok.then(|| name.to_owned())
}

/// gemini.google.com's usage page answer as windows: the 5-hour and weekly pools,
/// scoped [`APP_SCOPE`], and the plan. A login page or `viewer: null` is a signed-out
/// cookie.
fn parse_usage_page(body: &[u8]) -> Result<Answer, String> {
    let text = String::from_utf8_lossy(body);
    let trimmed = text.trim_start();
    if trimmed.starts_with('<') {
        return Err(SIGNED_OUT.to_owned());
    }
    let json = trimmed.strip_prefix(")]}'").unwrap_or(trimmed);
    let drift = || "gemini.google.com answered with something other than usage.".to_owned();
    let v: Value = serde_json::from_str(json.trim_start()).map_err(|_| drift())?;
    let items: Vec<&Value> = match &v {
        Value::Array(items) => items.iter().collect(),
        other => vec![other],
    };
    let viewer = items
        .iter()
        .filter_map(|item| item.get("data"))
        .find_map(|data| data.as_object().and_then(|d| d.get("viewer")))
        .ok_or_else(drift)?;
    if viewer.is_null() {
        return Err(SIGNED_OUT.to_owned());
    }
    let usage = viewer
        .get("rpcs")
        .and_then(|r| r.get("getUsageInfo"))
        .ok_or_else(drift)?;
    let mut windows = Vec::new();
    for pool in usage
        .get("pools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let minutes = match pool.get("poolType").and_then(Value::as_str) {
            Some("GXU_FIVE_HOURLY") => FIVE_HOURS,
            Some("GXU_WEEKLY") => WEEK,
            _ => continue,
        };
        let Some(used) = pool
            .get("percentageUsed")
            .and_then(Value::as_f64)
            .filter(|p| p.is_finite() && *p >= 0.0)
        else {
            continue;
        };
        windows.push(RateWindow {
            used_percent: (used * 100.0).min(100.0),
            window_minutes: Some(minutes),
            resets_at_ms: pool
                .get("gxu")
                .and_then(|g| g.get("windowRefreshesAt"))
                .and_then(Value::as_str)
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s.trim()).ok())
                .and_then(|t| u64::try_from(t.timestamp_millis()).ok()),
            scope: Some(APP_SCOPE.to_owned()),
        });
    }
    if windows.is_empty() {
        return Err("gemini.google.com reported no usage windows for this account.".to_owned());
    }
    windows.sort_by_key(|w| w.window_minutes);
    let plan = (usage.get("subscriptionTier").and_then(Value::as_str) == Some("TIER1"))
        .then(|| "Pro".to_owned());
    Ok(Answer { windows, plan })
}

/// A gemini.google.com cookie header as the user may paste it (with or without
/// `Cookie:`, across lines): `name=value` pairs joined by `; `, one of them a Google
/// session cookie (`SID`, `__Secure-1PSID`, …).
fn clean_cookie(input: &str) -> Option<String> {
    let input = input.trim();
    let input = input
        .strip_prefix("Cookie:")
        .or_else(|| input.strip_prefix("cookie:"))
        .unwrap_or(input);
    let pairs: Vec<&str> = input
        .split([';', '\n', '\r'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let named = |p: &&str| {
        p.split_once('=')
            .is_some_and(|(name, _)| !name.is_empty() && !name.contains(' '))
    };
    if pairs.is_empty() || !pairs.iter().all(named) {
        return None;
    }
    let has_session = pairs.iter().any(|p| {
        p.split_once('=')
            .is_some_and(|(name, value)| name.ends_with("SID") && !value.is_empty())
    });
    let cookie = pairs.join("; ");
    (has_session && cookie.len() <= MAX_COOKIE && header_ok(&cookie)).then_some(cookie)
}

/// Save a pasted gemini.google.com cookie (or remove it with `None`). The file is
/// readable by the user only and is written atomically.
///
/// # Errors
///
/// [`crate::Error::Io`] when the file cannot be written or removed, and
/// [`crate::Error::Invalid`] when the text is not a Google cookie header.
pub fn save_cookie(data_dir: &Path, input: Option<&str>) -> crate::Result<()> {
    let path = cookie_path(data_dir);
    let io = |source| crate::Error::Io {
        path: path.clone(),
        source,
    };
    let Some(input) = input else {
        return remove(&path)
            .map_err(|_| io(std::io::Error::other("could not remove the saved cookie")));
    };
    let cookie = clean_cookie(input).ok_or_else(|| {
        crate::Error::Invalid(
            "That is not a gemini.google.com cookie header (it needs SID=… or __Secure-1PSID=…)."
                .to_owned(),
        )
    })?;
    let dir = path
        .parent()
        .ok_or_else(|| io(std::io::Error::other("no folder")))?;
    crate::claude_limits::private_dir(dir).map_err(io)?;
    let tmp = dir.join(crate::fsutil::unique_tmp_name(&dir.join("gemini-cookie")));
    crate::claude_limits::write_private(&tmp, cookie.as_bytes()).map_err(io)?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io(e)
    })
}

/// True when a gemini.google.com cookie is saved (it is not read).
#[must_use]
pub fn has_cookie(data_dir: &Path) -> bool {
    cookie_path(data_dir).is_file()
}

fn read_cookie(data_dir: &Path) -> Option<String> {
    let file = std::fs::File::open(cookie_path(data_dir)).ok()?;
    let mut text = String::new();
    file.take(MAX_COOKIE as u64 + 1)
        .read_to_string(&mut text)
        .ok()?;
    clean_cookie(&text)
}

/// Keep only the windows of the sources still on (`local`, `web`); with both off the
/// reading is removed.
///
/// # Errors
///
/// [`crate::Error::Io`] when the reading cannot be rewritten or removed.
pub fn keep_sources(data_dir: &Path, local: bool, web: bool) -> crate::Result<()> {
    let path = gemini_limits_path(data_dir);
    let io = |source| crate::Error::Io {
        path: path.clone(),
        source,
    };
    let Some(mut reading) = gemini_limits(data_dir) else {
        return remove(&path).map_err(|e| io(std::io::Error::other(e)));
    };
    reading.windows.retain(|w| {
        if w.scope.as_deref() == Some(APP_SCOPE) {
            web
        } else {
            local
        }
    });
    if reading.windows.is_empty() {
        return remove(&path).map_err(|e| io(std::io::Error::other(e)));
    }
    if !reading
        .windows
        .iter()
        .any(|w| w.scope.as_deref() != Some(APP_SCOPE))
    {
        reading.source = Some(LimitSource::Web);
    }
    write_limits(&path, &reading).map_err(io)
}

fn remove(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// The last Gemini reading under `data_dir`, checked again on the way in (finite
/// percentages clamped to 0–100, 5-hour or weekly windows, short printable scopes and
/// plan names, the local or web source). `None` when there is none.
#[must_use]
pub fn gemini_limits(data_dir: &Path) -> Option<RateLimits> {
    let file = std::fs::File::open(gemini_limits_path(data_dir)).ok()?;
    let mut buf = Vec::new();
    file.take(STORED_MAX_BYTES + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > STORED_MAX_BYTES {
        return None;
    }
    let stored: RateLimits = serde_json::from_slice(&buf).ok()?;
    let windows: Vec<RateWindow> = stored
        .windows
        .into_iter()
        .filter(|w| w.used_percent.is_finite())
        .filter(|w| {
            w.window_minutes
                .is_none_or(|m| m == FIVE_HOURS || m == WEEK)
        })
        // A reading stored before plan-less groups were left out: drop them the same way.
        .filter(|w| {
            w.scope.as_deref() == Some(APP_SCOPE)
                || w.resets_at_ms.is_some_and(|ms| ms > 0)
                || w.used_percent > 0.0
        })
        .filter_map(|w| {
            let scope = clean_name(w.scope.as_deref()?)?;
            Some(RateWindow {
                used_percent: w.used_percent.clamp(0.0, 100.0),
                scope: Some(scope),
                ..w
            })
        })
        .collect();
    let source = stored
        .source
        .filter(|s| matches!(s, LimitSource::Oauth | LimitSource::Web | LimitSource::Cli));
    (!windows.is_empty() && source.is_some()).then(|| RateLimits {
        at_ms: stored.at_ms,
        plan: stored.plan.as_deref().and_then(clean_name),
        windows,
        source,
        resets: None,
    })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    const NOW: u64 = 1_763_000_000_000;

    /// What the fake saw: the URL or port and path, and the headers.
    type Seen = (String, Vec<(&'static str, String)>);

    #[derive(Default)]
    struct FakeHttp {
        gets: RefCell<Vec<Response>>,
        posts: RefCell<Vec<Result<Response, String>>>,
        seen: RefCell<Vec<Seen>>,
        /// The pid listening on every local port; the test hub's 4242 when unset.
        listener: Cell<Option<u32>>,
    }

    impl Http for FakeHttp {
        fn get(&self, request: &Request<'_>) -> Result<Response, String> {
            self.seen
                .borrow_mut()
                .push((request.url.to_owned(), request.headers.clone()));
            let mut answers = self.gets.borrow_mut();
            if answers.is_empty() {
                return Err("offline".to_owned());
            }
            Ok(answers.remove(0))
        }

        fn post_local(&self, request: &LocalPost<'_>) -> Result<Response, String> {
            let scheme = if request.tls { "https" } else { "http" };
            self.seen.borrow_mut().push((
                format!(
                    "{scheme}://127.0.0.1:{}{} {}",
                    request.port, request.path, request.body
                ),
                request.headers.clone(),
            ));
            let mut answers = self.posts.borrow_mut();
            if answers.is_empty() {
                return Err("Couldn't connect to server".to_owned());
            }
            answers.remove(0)
        }

        fn local_listeners(&self, _port: u16) -> Vec<u32> {
            vec![self.listener.get().unwrap_or(4242)]
        }
    }

    fn ok(body: &str) -> Response {
        status(200, body)
    }

    fn status(code: u16, body: &str) -> Response {
        Response {
            status: code,
            retry_after_secs: None,
            cf_mitigated: false,
            body: body.as_bytes().to_vec(),
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "yardmaster-gemini-limits-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A hand-written hub file; the token is made up.
    fn hub(dir: &Path, port: u16) {
        let daemon = hub_dir(dir);
        std::fs::create_dir_all(&daemon).unwrap();
        std::fs::write(
            daemon.join(format!("hub_{port}.json")),
            format!(
                r#"{{"pid":4242,"httpsPort":{},"httpPort":{port},"lsVersion":"2.31.0","csrfToken":"00000000-test-csrf-token-000000000000"}}"#,
                port + 2
            ),
        )
        .unwrap();
    }

    const SUMMARY: &str = r#"{"response":{"description":"Within each group, models share a weekly limit and a 5-hour limit.","groups":[
      {"displayName":"Gemini Models","buckets":[
        {"bucketId":"gemini-weekly","displayName":"Weekly Limit","remaining":{"remainingFraction":0.82},"resetTime":"2026-06-19T08:45:39Z"},
        {"bucketId":"gemini-5h","displayName":"Five Hour Limit","remaining":{"remainingFraction":0.91},"resetTime":"2026-06-15T11:39:34Z"}]},
      {"displayName":"Claude and GPT models","buckets":[
        {"bucketId":"3p-weekly","displayName":"Weekly Limit","remaining":{"case":"remainingFraction","value":0.64},"resetTime":"2026-06-20T00:39:54Z"},
        {"bucketId":"3p-5h","displayName":"Five Hour Limit","disabled":true,"remaining":{"remainingFraction":0.73}},
        {"bucketId":"3p-other","displayName":"Five Hour Limit","resetTime":"2026-06-15T12:52:10Z"}]}]}}"#;

    const STATUS: &str = r#"{"code":0,"userStatus":{"email":"someone@example.com","userTier":{"id":"g1-pro","name":"Google AI Pro"},"planStatus":{"planInfo":{"planName":"Pro"}}}}"#;

    const PAGE: &str = ")]}'\n[{\"data\":{\"viewer\":{\"rpcs\":{\"getUsageInfo\":{\"subscriptionTier\":\"TIER1\",\"pools\":[{\"poolType\":\"GXU_WEEKLY\",\"percentageUsed\":0.01786011,\"gxu\":{\"windowRefreshesAt\":\"2026-10-21T04:43:53.558273Z\"}},{\"poolType\":\"GXU_FIVE_HOURLY\",\"percentageUsed\":0.24,\"gxu\":{\"windowRefreshesAt\":\"2026-10-15T05:43:53.558200Z\"}},{\"poolType\":\"GXU_FIVE_HOURLY_NEW\",\"percentageUsed\":0.5}]}}}},\"errors\":[{\"message\":\"Unrelated upsell unavailable\"}]}]";

    /// agy must not run in these tests.
    struct NoAgy;

    impl AgyRunner for NoAgy {
        fn run(&self, _: &Path, _: &Path) -> AgyOutcome {
            panic!("agy ran");
        }
    }

    /// A fake agy: hands out its answers in turn and counts its runs.
    #[derive(Default)]
    struct FakeAgy {
        answers: RefCell<Vec<AgyOutcome>>,
        runs: RefCell<usize>,
    }

    impl AgyRunner for FakeAgy {
        fn run(&self, _: &Path, probe_dir: &Path) -> AgyOutcome {
            assert!(probe_dir.ends_with("gemini-probe"));
            *self.runs.borrow_mut() += 1;
            let mut answers = self.answers.borrow_mut();
            if answers.is_empty() {
                return AgyOutcome::Failed("agy did not answer.".to_owned());
            }
            answers.remove(0)
        }
    }

    /// A hand-written `agy -p /usage --output-format json` report.
    const AGY_USAGE: &str = r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[
      {"name":"Gemini Models","buckets":[
        {"id":"gemini-weekly","name":"Weekly Limit","window":"weekly","remaining_fraction":0.5,"reset_time":"2026-06-19T08:45:39Z","disabled":false},
        {"id":"gemini-5h","name":"Five Hour Limit","window":"5h","remaining_fraction":0.75,"reset_time":"2026-06-15T11:39:34Z","disabled":false}]},
      {"name":"Claude and GPT models","buckets":[
        {"id":"3p-weekly","name":"Weekly Limit","window":"weekly","remaining_fraction":1.0,"disabled":false},
        {"id":"3p-5h","name":"Five Hour Limit","window":"5h","remaining_fraction":1.0,"disabled":false}]}]}}}"#;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn the_quota_summary_becomes_scoped_windows() {
        let windows = parse_quota_summary(SUMMARY.as_bytes()).unwrap();
        let shape: Vec<(Option<u64>, Option<&str>)> = windows
            .iter()
            .map(|w| (w.window_minutes, w.scope.as_deref()))
            .collect();
        assert_eq!(
            shape,
            vec![
                (Some(300), Some("Gemini models")),
                (Some(10080), Some("Gemini models")),
                (Some(10080), Some("Claude + GPT")),
            ],
            "disabled and fraction-less buckets are left out"
        );
        assert!(close(windows[0].used_percent, 9.0));
        assert!(close(windows[1].used_percent, 18.0));
        assert!(close(windows[2].used_percent, 36.0));
        assert_eq!(windows[0].resets_at_ms, Some(1_781_523_574_000));
        assert!(parse_quota_summary(br#"{"code":7,"groups":[]}"#).is_err());
        assert!(parse_quota_summary(br#"{"response":{"groups":[]}}"#).is_err());
        assert!(parse_quota_summary(b"<html>").is_err());
        let other = parse_quota_summary(
            br#"{"groups":[{"name":"Gemini 4 Argon","buckets":[{"id":"gemini-argon-wtu-weekly","remainingFraction":1.5,"resetTime":"2026-06-19T08:45:39Z"}]}]}"#,
        )
        .unwrap();
        assert_eq!(other[0].scope.as_deref(), Some("Gemini 4 Argon"));
        assert!(close(other[0].used_percent, 0.0), "fractions are clamped");
    }

    #[test]
    fn the_plan_is_the_tier_name_and_nothing_else() {
        assert_eq!(
            parse_plan(STATUS.as_bytes()).as_deref(),
            Some("Google AI Pro")
        );
        assert_eq!(
            parse_plan(br#"{"userStatus":{"planStatus":{"planInfo":{"planName":"Pro"}}}}"#)
                .as_deref(),
            Some("Pro")
        );
        assert_eq!(parse_plan(br#"{"userStatus":{"email":"x@y.z"}}"#), None);
    }

    #[test]
    fn the_usage_page_becomes_app_windows() {
        let answer = parse_usage_page(PAGE.as_bytes()).unwrap();
        assert_eq!(answer.plan.as_deref(), Some("Pro"));
        assert_eq!(answer.windows.len(), 2);
        assert_eq!(answer.windows[0].window_minutes, Some(300));
        assert!(close(answer.windows[0].used_percent, 24.0));
        assert_eq!(answer.windows[1].window_minutes, Some(10080));
        assert!(answer
            .windows
            .iter()
            .all(|w| w.scope.as_deref() == Some(APP_SCOPE) && w.resets_at_ms.is_some()));
        for signed_out in [
            "<!doctype html><html>",
            r#")]}'
[{"data":{"viewer":null}}]"#,
        ] {
            assert_eq!(
                parse_usage_page(signed_out.as_bytes()).unwrap_err(),
                SIGNED_OUT
            );
        }
        assert!(parse_usage_page(br#"[{"data":{},"errors":[{"message":"x"}]}]"#).is_err());
        let empty = br#"[{"data":{"viewer":{"rpcs":{"getUsageInfo":{"pools":[]}}}}}]"#;
        assert!(parse_usage_page(empty).is_err());
    }

    #[test]
    fn pasted_cookies_are_cleaned_and_checked() {
        assert_eq!(
            clean_cookie("Cookie: SID=abc; HSID=def;\n __Secure-1PSID=ghi ").as_deref(),
            Some("SID=abc; HSID=def; __Secure-1PSID=ghi")
        );
        assert_eq!(
            clean_cookie("__Secure-1PSID=x").as_deref(),
            Some("__Secure-1PSID=x")
        );
        for bad in [
            "",
            "hello",
            "NID=1; AEC=2",
            "SID=",
            "SID=a\"b",
            "SID=a\\b",
            "bad name=1; SID=2",
        ] {
            assert_eq!(clean_cookie(bad), None, "{bad}");
        }
        assert_eq!(
            clean_cookie(&format!("SID={}", "a".repeat(MAX_COOKIE))),
            None
        );
    }

    #[test]
    fn the_cookie_file_is_private_and_removable() {
        let dir = temp("cookie");
        assert!(save_cookie(&dir, Some("not a cookie")).is_err());
        assert!(!has_cookie(&dir));
        save_cookie(&dir, Some("SID=abc; HSID=def")).unwrap();
        assert!(has_cookie(&dir));
        assert_eq!(read_cookie(&dir).as_deref(), Some("SID=abc; HSID=def"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(cookie_path(&dir))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        save_cookie(&dir, None).unwrap();
        assert!(!has_cookie(&dir));
        save_cookie(&dir, None).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_hub_file_is_checked_and_the_newest_wins() {
        let dir = temp("hub");
        assert_eq!(read_hub(&hub_dir(&dir)).err().as_deref(), Some(NOT_RUNNING));
        assert!(!app_running(&hub_dir(&dir)));
        hub(&dir, 51902);
        assert!(app_running(&hub_dir(&dir)));
        let got = read_hub(&hub_dir(&dir)).unwrap();
        assert_eq!((got.http_port, got.https_port), (Some(51902), Some(51904)));
        let daemon = hub_dir(&dir);
        for (name, text) in [
            ("hub_1.json", r#"{"httpPort":1,"csrfToken":"short"}"#),
            ("hub_2.json", r#"{"csrfToken":"0123456789abcdef"}"#),
            (
                "hub_3.json",
                r#"{"httpPort":70000,"csrfToken":"0123456789\"abcdef"}"#,
            ),
        ] {
            std::fs::remove_dir_all(&daemon).unwrap();
            std::fs::create_dir_all(&daemon).unwrap();
            std::fs::write(daemon.join(name), text).unwrap();
            assert!(read_hub(&daemon).is_err(), "{name}");
        }
        std::fs::write(daemon.join("hub_x.json"), "{}").unwrap();
        std::fs::write(daemon.join("other.json"), "{}").unwrap();
        assert_eq!(hub_files(&daemon).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stale_hub_file_never_sends_the_token_to_another_process() {
        let dir = temp("stale-hub");
        hub(&dir, 51902);
        let http = FakeHttp::default();
        // The app quit and something else now listens on its ports.
        http.listener.set(Some(999));
        http.posts.borrow_mut().push(Ok(ok(SUMMARY)));
        let req = GeminiRequest {
            local: true,
            web: false,
            data_dir: dir.clone(),
            hub_dir: Some(hub_dir(&dir)),
            now_ms: NOW,
            cli: false,
            agy: None,
        };
        let report = GeminiLimitsFetcher::new().fetch_with(&http, &NoAgy, &req);
        assert!(http.seen.borrow().is_empty(), "nothing is sent");
        // A closed app is a normal state, not an error.
        assert_eq!(report.local_error, None);
        assert!(report.reading.is_none());
        // A hub file without a pid is not trusted at all.
        let daemon = hub_dir(&dir);
        std::fs::write(
            daemon.join("hub_51902.json"),
            r#"{"httpPort":51902,"csrfToken":"0123456789abcdef"}"#,
        )
        .unwrap();
        assert!(read_hub(&daemon).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_asks_plain_http_on_loopback_then_https_and_stores_one_reading() {
        let dir = temp("local");
        hub(&dir, 51902);
        let http = FakeHttp::default();
        // Plain HTTP is refused; HTTPS answers the quota and the status.
        http.posts.borrow_mut().extend([
            Err("Couldn't connect to server".to_owned()),
            Ok(ok(SUMMARY)),
            Ok(ok(STATUS)),
        ]);
        let req = GeminiRequest {
            local: true,
            web: false,
            data_dir: dir.clone(),
            hub_dir: Some(hub_dir(&dir)),
            now_ms: NOW,
            cli: false,
            agy: None,
        };
        let report = GeminiLimitsFetcher::new().fetch_with(&http, &NoAgy, &req);
        assert_eq!((report.local_error, report.web_error), (None, None));
        let reading = report.reading.unwrap();
        assert_eq!(reading.plan.as_deref(), Some("Google AI Pro"));
        assert_eq!(reading.source, Some(LimitSource::Oauth));
        assert_eq!(reading.windows.len(), 3);
        assert_eq!(gemini_limits(&dir), Some(reading));
        let seen = http.seen.borrow();
        let urls: Vec<&str> = seen.iter().map(|s| s.0.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "http://127.0.0.1:51902/exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary {\"forceRefresh\":true}",
                "https://127.0.0.1:51904/exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary {\"forceRefresh\":true}",
                "https://127.0.0.1:51904/exa.language_server_pb.LanguageServerService/GetUserStatus {\"metadata\":{\"ideName\":\"antigravity\",\"extensionName\":\"antigravity\",\"ideVersion\":\"unknown\",\"locale\":\"en\"}}",
            ]
        );
        assert!(seen.iter().all(|(_, headers)| headers.contains(&(
            "X-Codeium-Csrf-Token",
            "00000000-test-csrf-token-000000000000".to_owned()
        ))));
        let stored = std::fs::read_to_string(gemini_limits_path(&dir)).unwrap();
        assert!(!stored.contains("csrf") && !stored.contains("example.com"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn both_sources_merge_and_a_failure_keeps_the_last_windows() {
        let dir = temp("merge");
        hub(&dir, 51902);
        save_cookie(&dir, Some("SID=abc")).unwrap();
        let req = GeminiRequest {
            local: true,
            web: true,
            data_dir: dir.clone(),
            hub_dir: Some(hub_dir(&dir)),
            now_ms: NOW,
            cli: false,
            agy: None,
        };
        let mut fetcher = GeminiLimitsFetcher::new();
        let http = FakeHttp::default();
        http.posts
            .borrow_mut()
            .extend([Ok(ok(SUMMARY)), Ok(status(500, ""))]);
        http.gets.borrow_mut().push(ok(PAGE));
        let first = fetcher.fetch_with(&http, &NoAgy, &req).reading.unwrap();
        assert_eq!(first.windows.len(), 5);
        assert_eq!(first.plan.as_deref(), Some("Pro"), "the status call failed");
        assert_eq!(
            first.windows.last().unwrap().scope.as_deref(),
            Some(APP_SCOPE)
        );
        let cookie = &http.seen.borrow()[2];
        assert!(cookie
            .0
            .starts_with("https://gemini.google.com/_/BardChatUi/"));
        assert!(cookie.1.contains(&("Cookie", "SID=abc".to_owned())));

        // Next time the app is closed and the cookie is signed out: both keep their
        // last windows and say why.
        std::fs::remove_dir_all(hub_dir(&dir)).unwrap();
        let http = FakeHttp::default();
        http.gets.borrow_mut().push(status(401, ""));
        let later = GeminiRequest {
            now_ms: NOW + 60_000,
            ..req.clone()
        };
        let report = fetcher.fetch_with(&http, &NoAgy, &later);
        assert_eq!(report.local_error, None, "a closed app is no error");
        assert_eq!(report.web_error.as_deref(), Some(SIGNED_OUT));
        let kept = report.reading.unwrap();
        assert_eq!(kept.windows, first.windows);
        assert_eq!(kept.at_ms, NOW, "nothing new");

        // Only the web source is asked (the app asks it less often): the local windows
        // stay.
        let http = FakeHttp::default();
        http.gets.borrow_mut().push(ok(PAGE));
        let web_only = GeminiRequest {
            local: false,
            now_ms: NOW + 120_000,
            ..req.clone()
        };
        let report = fetcher.fetch_with(&http, &NoAgy, &web_only);
        assert!(report.local_error.is_none() && report.web_error.is_none());
        assert_eq!(report.reading.unwrap().windows.len(), 5);

        // The web source turned off: its windows go.
        keep_sources(&dir, true, false).unwrap();
        let local_only = gemini_limits(&dir).unwrap();
        assert_eq!(local_only.windows.len(), 3);
        assert!(local_only
            .windows
            .iter()
            .all(|w| w.scope.as_deref() != Some(APP_SCOPE)));
        keep_sources(&dir, false, false).unwrap();
        assert!(gemini_limits(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_429_holds_the_web_source() {
        let dir = temp("hold");
        save_cookie(&dir, Some("SID=abc")).unwrap();
        let req = GeminiRequest {
            local: false,
            web: true,
            data_dir: dir.clone(),
            hub_dir: None,
            now_ms: NOW,
            cli: false,
            agy: None,
        };
        let mut fetcher = GeminiLimitsFetcher::new();
        let http = FakeHttp::default();
        http.gets.borrow_mut().push(Response {
            retry_after_secs: Some(120),
            ..status(429, "")
        });
        let report = fetcher.fetch_with(&http, &NoAgy, &req);
        assert!(report.web_error.unwrap().contains("2 min"));
        assert!(report.reading.is_none());
        let report = fetcher.fetch_with(
            &http,
            &NoAgy,
            &GeminiRequest {
                now_ms: NOW + 60_000,
                ..req
            },
        );
        assert!(report.web_error.unwrap().contains("1 more min"));
        assert_eq!(
            http.seen.borrow().len(),
            1,
            "no second request during the hold"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stored_reading_is_checked_on_the_way_in() {
        let dir = temp("stored");
        let path = gemini_limits_path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"at_ms":1,"plan":"Google AI Pro","source":"oauth","windows":[
              {"used_percent":150,"window_minutes":300,"resets_at_ms":null,"scope":"Gemini models"},
              {"used_percent":5,"window_minutes":60,"resets_at_ms":null,"scope":"Gemini models"},
              {"used_percent":5,"window_minutes":300,"resets_at_ms":null},
              {"used_percent":5,"window_minutes":300,"resets_at_ms":null,"scope":"\u0007bell"}]}"#,
        )
        .unwrap();
        let got = gemini_limits(&dir).unwrap();
        assert_eq!(got.windows.len(), 1);
        assert!(close(got.windows[0].used_percent, 100.0));
        std::fs::write(
            &path,
            r#"{"at_ms":1,"source":"relay","windows":[{"used_percent":5,"window_minutes":300,"resets_at_ms":null,"scope":"Gemini app"}]}"#,
        )
        .unwrap();
        assert!(gemini_limits(&dir).is_none(), "not a Gemini source");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn groups_the_plan_does_not_have_are_left_out() {
        // The server lists Claude + GPT for every account; without them on the plan
        // the buckets are full and no window is running.
        let summary = br#"{"groups":[
          {"displayName":"Gemini Models","buckets":[
            {"bucketId":"gemini-5h","displayName":"Five Hour Limit","remainingFraction":1.0,"resetTime":"2026-06-15T11:39:34Z"}]},
          {"displayName":"Claude and GPT models","buckets":[
            {"bucketId":"3p-weekly","displayName":"Weekly Limit","remainingFraction":1.0},
            {"bucketId":"3p-5h","displayName":"Five Hour Limit","remainingFraction":1.0}]}]}"#;
        let windows = parse_quota_summary(summary).unwrap();
        assert_eq!(windows.len(), 1, "an unused window the plan has stays");
        assert_eq!(windows[0].scope.as_deref(), Some("Gemini models"));
        let none = br#"{"groups":[{"displayName":"Claude and GPT models","buckets":[
            {"bucketId":"3p-weekly","remainingFraction":1.0}]}]}"#;
        assert!(parse_quota_summary(none).is_err());
        // agy says "no window running" with the epoch, as a number or a date.
        let epoch: Vec<Value> = serde_json::from_str(
            r#"[{"name":"Claude and GPT models","buckets":[
                {"id":"3p-5h","remaining_fraction":1.0,"reset_time":0},
                {"id":"3p-weekly","remaining_fraction":1.0,"reset_time":"1970-01-01T00:00:00Z"}]}]"#,
        )
        .unwrap();
        assert!(windows_from_groups(&epoch).is_none());

        // A reading stored before this rule drops them on the way in.
        let dir = temp("planless");
        let path = gemini_limits_path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"at_ms":1,"source":"oauth","windows":[
              {"used_percent":0,"window_minutes":300,"resets_at_ms":1781523574000,"scope":"Gemini models"},
              {"used_percent":0,"window_minutes":300,"resets_at_ms":null,"scope":"Claude + GPT"},
              {"used_percent":0,"window_minutes":10080,"resets_at_ms":0,"scope":"Claude + GPT"},
              {"used_percent":0,"window_minutes":300,"resets_at_ms":null,"scope":"Gemini app"}]}"#,
        )
        .unwrap();
        let got = gemini_limits(&dir).unwrap();
        let scopes: Vec<_> = got.windows.iter().map(|w| w.scope.clone()).collect();
        assert_eq!(
            scopes,
            vec![Some("Gemini models".to_owned()), Some(APP_SCOPE.to_owned())]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn agy_reads_the_quota_while_the_app_is_closed() {
        let dir = temp("agy");
        let req = GeminiRequest {
            local: true,
            web: false,
            data_dir: dir.clone(),
            hub_dir: Some(hub_dir(&dir)),
            now_ms: NOW,
            cli: true,
            agy: Some(PathBuf::from("/fake/agy")),
        };
        let mut fetcher = GeminiLimitsFetcher::new();
        let agy = FakeAgy::default();
        agy.answers
            .borrow_mut()
            .push(AgyOutcome::Output(AGY_USAGE.as_bytes().to_vec()));
        let report = fetcher.fetch_with(&FakeHttp::default(), &agy, &req);
        assert_eq!(
            report.local_error, None,
            "the app being closed is why agy ran"
        );
        assert_eq!(report.cli_error, None);
        let reading = report.reading.unwrap();
        assert_eq!(reading.source, Some(LimitSource::Cli));
        let shape: Vec<(Option<u64>, f64)> = reading
            .windows
            .iter()
            .map(|w| (w.window_minutes, w.used_percent))
            .collect();
        assert_eq!(shape, vec![(Some(300), 25.0), (Some(10080), 50.0)]);
        assert_eq!(gemini_limits(&dir), Some(reading.clone()));

        // agy fails next time: the windows stay and keep their source.
        let report = fetcher.fetch_with(
            &FakeHttp::default(),
            &agy,
            &GeminiRequest {
                now_ms: NOW + 60_000,
                ..req.clone()
            },
        );
        assert_eq!(report.cli_error.as_deref(), Some("agy did not answer."));
        assert_eq!(report.local_error, None);
        let kept = report.reading.unwrap();
        assert_eq!(kept.windows, reading.windows);
        assert_eq!(kept.source, Some(LimitSource::Cli));

        // With the app open its server answers and agy is not run.
        hub(&dir, 51902);
        let http = FakeHttp::default();
        http.posts
            .borrow_mut()
            .extend([Ok(ok(SUMMARY)), Ok(ok(STATUS))]);
        let runs = *agy.runs.borrow();
        let report = fetcher.fetch_with(
            &http,
            &agy,
            &GeminiRequest {
                now_ms: NOW + 120_000,
                ..req.clone()
            },
        );
        assert_eq!(*agy.runs.borrow(), runs);
        assert_eq!(report.reading.unwrap().source, Some(LimitSource::Oauth));

        // No agy at all says where it lives.
        std::fs::remove_dir_all(hub_dir(&dir)).unwrap();
        let report = fetcher.fetch_with(
            &FakeHttp::default(),
            &NoAgy,
            &GeminiRequest {
                agy: None,
                now_ms: NOW + 180_000,
                ..req
            },
        );
        assert_eq!(report.cli_error, None);
        assert_eq!(report.cli_setup, Some(CliSetup::Missing));
        assert_eq!(report.local_error, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_closed_app_is_never_an_error_and_agy_setup_is_classified() {
        let dir = temp("setup");
        let req = GeminiRequest {
            local: true,
            web: false,
            data_dir: dir.clone(),
            hub_dir: Some(hub_dir(&dir)),
            now_ms: NOW,
            cli: false,
            agy: None,
        };
        let mut fetcher = GeminiLimitsFetcher::new();
        // Only the app is asked and it is closed: no error, no setup, no reading.
        let report = fetcher.fetch_with(&FakeHttp::default(), &NoAgy, &req);
        assert_eq!(
            (report.local_error, report.cli_error, report.cli_setup),
            (None, None, None)
        );
        assert!(report.reading.is_none());
        // No hub folder known at all is the same.
        let report = fetcher.fetch_with(
            &FakeHttp::default(),
            &NoAgy,
            &GeminiRequest {
                hub_dir: None,
                ..req.clone()
            },
        );
        assert_eq!(report.local_error, None);

        // agy signed out: a setup, with none of agy's own text anywhere.
        let agy = FakeAgy::default();
        agy.answers.borrow_mut().push(AgyOutcome::Output(
            br#"{"status":"ERROR","response":"Please sign in as someone@example.com"}"#.to_vec(),
        ));
        let ask = GeminiRequest {
            local: false,
            cli: true,
            agy: Some(PathBuf::from("/fake/agy")),
            ..req.clone()
        };
        let report = fetcher.fetch_with(&FakeHttp::default(), &agy, &ask);
        assert_eq!(report.cli_setup, Some(CliSetup::SignedOut));
        assert_eq!(report.cli_error, None);
        assert!(!format!("{report:?}").contains("example.com"));

        // Any other agy failure stays a sentence, with no setup.
        let report = fetcher.fetch_with(&FakeHttp::default(), &agy, &ask);
        assert_eq!(report.cli_setup, None);
        assert_eq!(report.cli_error.as_deref(), Some("agy did not answer."));

        // agy answering clears it.
        agy.answers
            .borrow_mut()
            .push(AgyOutcome::Output(AGY_USAGE.as_bytes().to_vec()));
        let report = fetcher.fetch_with(&FakeHttp::default(), &agy, &ask);
        assert_eq!((report.cli_setup, report.cli_error), (None, None));
        assert!(report.reading.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
