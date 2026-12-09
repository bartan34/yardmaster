//! Cursor's plan usage, asked of cursor.com the way CodexBar does it
//! (steipete/CodexBar, MIT; `CursorStatusProbe.swift` and `CursorAppAuth.swift`; ideas
//! only, no code copied). Cursor keeps no usage on disk, so it is asked for, and only
//! when the user picks a source in Settings (off by default):
//!
//! | Source | Credential |
//! |---|---|
//! | App | Cursor's own sign-in: `cursorAuth/accessToken` in its `state.vscdb`, read-only |
//! | Cookie | a `WorkosCursorSessionToken` cookie the user pasted |
//!
//! Cursor 3.27 and later keep that sign-in encrypted the way Chromium's safe storage
//! does on macOS (`cursor-safe-storage:v1:` + base64 of `v10` + AES-128-CBC, the key
//! PBKDF2-HMAC-SHA1 of a password in the Keychain item "Cursor Safe Storage", salt
//! `saltysalt`, 1003 rounds, IV of 16 spaces; layout from CodexBar's
//! `CursorAppAuth.swift`, MIT, ideas only). Yardmaster reads that password with
//! `/usr/bin/security` under the same Keychain setting as Claude Code's sign-in (by
//! default only on a click; macOS asks the user first), keeps the derived key in
//! memory for later fetches, and never writes, logs, or stores the key or the token.
//!
//! One `GET https://cursor.com/api/usage-summary` with that cookie gives the plan and
//! the billing cycle (one window, resetting at the cycle's end). Then one
//! `POST https://cursor.com/api/dashboard/get-current-period-usage` (body `{}`, the
//! dashboard's own call, `Origin: https://cursor.com`) gives the shares the dashboard
//! shows, "Cursor models" (`autoPercentUsed`) and "Other models" (`apiPercentUsed`),
//! which replace the summary's blended total; that summary can lag the dashboard and
//! leave them out on Enterprise seats. When neither has a plan meter (legacy request
//! plans), the personal cap or the team pool gives the share, and one more
//! `GET https://cursor.com/api/usage?user=<id>` (same cookie) asks for a request quota,
//! which wins when there is one. Dollar amounts are not read (Yardmaster shows no
//! prices). With the same cookie, [`crate::cursor_usage`] reads the token counts.
//!
//! Rules (CLAUDE.md, "Cursor limits"): the token and the cookie stay in memory or in
//! the user's own files, travel only on stdin to `curl` and only to cursor.com, are
//! never logged, and are never refreshed or written back to Cursor; a 429 holds the
//! source for `Retry-After` or five minutes.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Serialize;
use serde_json::Value;
use yardmaster_core::{CursorLimitsSource, KeychainAccess};

use crate::claude_limits::http::{header_ok, Curl, Http, Request, Response};
use crate::claude_limits::{KEYCHAIN_WAIT_BACKGROUND, KEYCHAIN_WAIT_CLICK};
use crate::model::{LimitSource, RateLimits, RateWindow};
use crate::quota::write_limits;

const USAGE_URL: &str = "https://cursor.com/api/usage-summary";
/// Legacy request plans' quota, asked only when the summary has no plan meter.
const REQUESTS_URL: &str = "https://cursor.com/api/usage";
/// The dashboard's current-period usage (a POST with an empty JSON body).
const PERIOD_URL: &str = "https://cursor.com/api/dashboard/get-current-period-usage";
/// The scope of the share of Cursor's own models (Auto, Composer): `autoPercentUsed`.
pub const CURSOR_MODELS: &str = "Cursor models";
/// The scope of the share of other vendors' models: `apiPercentUsed`.
pub const OTHER_MODELS: &str = "Other models";
/// The scope of the personal cap or team pool when it is shown beside the shares.
pub const ON_DEMAND: &str = "On-demand";
const TIMEOUT: Duration = Duration::from_secs(15);
/// How long a 429 holds the source when no `Retry-After` came.
const RATE_LIMIT_HOLD_MS: u64 = 5 * 60 * 1000;
/// The longest a `Retry-After` may hold it.
const RATE_LIMIT_MAX_MS: u64 = 60 * 60 * 1000;
/// The longest token or cookie accepted.
const MAX_CREDENTIAL: usize = 8192;
/// Cursor 3.27 and later keep the token encrypted (`cursor-safe-storage:v1:<base64>`).
const ENCRYPTED_PREFIX: &str = "cursor-safe-storage:";
const SEALED_PREFIX: &str = "cursor-safe-storage:v1:";
/// The Keychain item Cursor keeps its safe-storage password in, and the account names
/// it has used (newest first).
#[cfg(target_os = "macos")]
const SAFE_STORAGE_SERVICE: &str = "Cursor Safe Storage";
#[cfg(target_os = "macos")]
const SAFE_STORAGE_ACCOUNTS: &[&str] = &["Cursor Key", "Cursor"];
const SEALED_NEEDS_CLICK: &str = "Cursor encrypts its sign-in with a key in the macOS \
     Keychain. Click Refresh to let Yardmaster read it (macOS asks first).";
const SEALED_NEVER: &str = "Cursor encrypts its sign-in with a key in the macOS Keychain, \
     and Settings → Limits say never to read the Keychain. Allow it there, or pick Cookie.";
const SEALED_UNREADABLE: &str = "Cursor's sign-in could not be opened with the key in the \
     Keychain. Open Cursor and sign in again, or pick Cookie in Settings → Limits.";
/// The most a stored reading may weigh when read back.
const STORED_MAX_BYTES: u64 = 64 * 1024;
const DAY_MINUTES: u64 = 24 * 60;
/// A billing cycle is a month; anything outside these lengths is not one.
const CYCLE_MIN: u64 = 20 * DAY_MINUTES;
const CYCLE_MAX: u64 = 35 * DAY_MINUTES;
/// The plan names Yardmaster writes.
const PLANS: &[&str] = &[
    "Free",
    "Trial",
    "Pro",
    "Pro+",
    "Ultra",
    "Business",
    "Enterprise",
];
/// The scopes Yardmaster writes.
const SCOPES: &[&str] = &[CURSOR_MODELS, OTHER_MODELS, ON_DEMAND];

/// Where Cursor's last reading is kept: `limits/cursor.json` under Yardmaster's data
/// directory.
#[must_use]
pub fn cursor_limits_path(data_dir: &Path) -> PathBuf {
    data_dir.join("limits").join("cursor.json")
}

/// Where a pasted cursor.com cookie is kept: `secrets/cursor-session-cookie` under
/// Yardmaster's data directory, readable by the user only.
#[must_use]
pub fn cookie_path(data_dir: &Path) -> PathBuf {
    data_dir.join("secrets").join("cursor-session-cookie")
}

/// Cursor's state database under its user folder ([`crate::paths::cursor_user_dir`]).
#[must_use]
pub fn state_db_path(user_dir: &Path) -> PathBuf {
    user_dir.join("globalStorage").join("state.vscdb")
}

/// True when Cursor's state database exists (it is not opened).
#[must_use]
pub fn app_state_found(user_dir: &Path) -> bool {
    state_db_path(user_dir).is_file()
}

/// One ask for a reading.
#[derive(Debug, Clone)]
pub struct CursorRequest {
    /// Where the credential comes from.
    pub source: CursorLimitsSource,
    /// Yardmaster's data directory (`yardmaster_core::data_dir()`).
    pub data_dir: PathBuf,
    /// Cursor's user folder ([`crate::paths::cursor_user_dir`]).
    pub user_dir: Option<PathBuf>,
    /// Now, milliseconds since the Unix epoch.
    pub now_ms: u64,
    /// Whether the Keychain may be read for Cursor's safe-storage key (the same
    /// setting as Claude Code's sign-in).
    pub keychain: KeychainAccess,
    /// The user asked (a click or a source just picked); "On click" reads only then.
    pub user_action: bool,
}

/// The outcome of [`CursorLimitsFetcher::fetch`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CursorReport {
    /// The new reading (already stored), when there is one.
    pub reading: Option<RateLimits>,
    /// Why there is none, as a sentence.
    pub error: Option<String>,
}

impl CursorReport {
    /// True when the only thing missing is a click: Cursor's key is in the Keychain
    /// and the "On click" setting kept the background from reading it.
    #[must_use]
    pub fn needs_click(&self) -> bool {
        self.error.as_deref() == Some(SEALED_NEEDS_CLICK)
    }

    fn failed(why: impl Into<String>) -> Self {
        Self {
            reading: None,
            error: Some(why.into()),
        }
    }
}

/// Keeps a 429 hold between fetches, and Cursor's safe-storage key once the Keychain
/// handed it over (in memory only, so "On click" asks once per launch). Lives as long
/// as the app.
#[derive(Default)]
pub struct CursorLimitsFetcher {
    hold_until_ms: Option<u64>,
    sealing_key: Option<[u8; 16]>,
    /// When the token counts were last asked for.
    tokens_at_ms: Option<u64>,
}

impl std::fmt::Debug for CursorLimitsFetcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CursorLimitsFetcher")
            .field("hold_until_ms", &self.hold_until_ms)
            .field("sealing_key", &self.sealing_key.map(|_| "<in memory>"))
            .field("tokens_at_ms", &self.tokens_at_ms)
            .finish()
    }
}

/// Where Cursor's safe-storage password comes from: the Keychain, or a fake in tests.
pub(crate) trait SafeStorage {
    /// Whether this system keeps it where Yardmaster can ask (macOS).
    fn supported(&self) -> bool;
    /// The candidate passwords, newest account first; `Err` says why there are none.
    fn passwords(&self, wait: Duration) -> Result<Vec<Vec<u8>>, String>;
}

/// The macOS Keychain, read with `/usr/bin/security`.
struct Keychain;

impl SafeStorage for Keychain {
    fn supported(&self) -> bool {
        cfg!(target_os = "macos")
    }

    #[cfg(target_os = "macos")]
    fn passwords(&self, wait: Duration) -> Result<Vec<Vec<u8>>, String> {
        let found = crate::safe_storage::keychain_passwords(
            SAFE_STORAGE_SERVICE,
            SAFE_STORAGE_ACCOUNTS,
            wait,
        );
        if found.is_empty() {
            return Err("macOS did not hand over Cursor's key from the Keychain.".to_owned());
        }
        Ok(found)
    }

    #[cfg(not(target_os = "macos"))]
    fn passwords(&self, _wait: Duration) -> Result<Vec<Vec<u8>>, String> {
        Err(SEALED_UNSUPPORTED.to_owned())
    }
}

const SEALED_UNSUPPORTED: &str = "Cursor encrypts its sign-in on this system in a way \
     Yardmaster does not read. Pick Cookie in Settings → Limits and paste a cursor.com \
     cookie instead.";

impl CursorLimitsFetcher {
    /// A fetcher with no hold.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask cursor.com with the credential `request` names, store the reading, and say
    /// what happened.
    pub fn fetch(&mut self, request: &CursorRequest) -> CursorReport {
        self.fetch_with(&Curl, &Keychain, request)
    }

    pub(crate) fn fetch_with(
        &mut self,
        http: &dyn Http,
        storage: &dyn SafeStorage,
        req: &CursorRequest,
    ) -> CursorReport {
        if req.keychain == KeychainAccess::Never {
            self.sealing_key = None;
        }
        if let Some(until) = self.hold_until_ms.filter(|u| *u > req.now_ms) {
            let minutes = (until - req.now_ms).div_ceil(60_000);
            return CursorReport::failed(format!(
                "cursor.com asked to slow down; Yardmaster waits {minutes} more min."
            ));
        }
        let (cookie, source) = match req.source {
            CursorLimitsSource::Off => {
                return CursorReport::failed("Cursor limits are off. Pick a source in Settings.")
            }
            CursorLimitsSource::App => {
                let Some(user_dir) = req.user_dir.as_deref() else {
                    return CursorReport::failed("Cursor's folder was not found.");
                };
                match self.app_cookie(&state_db_path(user_dir), storage, req) {
                    Ok(cookie) => (cookie, LimitSource::Oauth),
                    Err(why) => return CursorReport::failed(why),
                }
            }
            CursorLimitsSource::Cookie => match read_cookie(&req.data_dir) {
                Some(cookie) => (cookie, LimitSource::Web),
                None => {
                    return CursorReport::failed(
                        "No cursor.com cookie is saved. Paste one in Settings.",
                    )
                }
            },
        };
        let response = match http.get(&Request {
            url: USAGE_URL,
            headers: vec![
                ("Cookie", format!("WorkosCursorSessionToken={cookie}")),
                ("Accept", "application/json".to_owned()),
            ],
            timeout: TIMEOUT,
        }) {
            Ok(r) => r,
            Err(why) => return CursorReport::failed(why),
        };
        if response.status == 429 {
            let hold = self.record_rate_limit(req.now_ms, response.retry_after_secs);
            return CursorReport::failed(format!(
                "cursor.com asked to slow down; Yardmaster waits {} min.",
                hold.div_ceil(60_000)
            ));
        }
        if response.status != 200 {
            return CursorReport::failed(http_error(&response, req.source));
        }
        let summary = match parse_summary(&response.body, req.now_ms) {
            Ok(s) => s,
            Err(why) => return CursorReport::failed(why),
        };
        self.hold_until_ms = None;
        let Summary {
            mut limits,
            metered,
            capped,
        } = summary;
        let mut metered = metered;
        match period_usage(http, &cookie) {
            Ok(Some(period)) => {
                metered |= apply_period(&mut limits, &period, metered, capped);
            }
            Ok(None) => {}
            Err(retry_after) => {
                self.record_rate_limit(req.now_ms, retry_after);
            }
        }
        if !metered && self.hold_until_ms.is_none() {
            match request_quota(http, &cookie) {
                Ok(Some(used)) => {
                    // A request plan's quota is its meter; the token shares mean nothing there.
                    limits.windows.truncate(1);
                    if let Some(w) = limits.windows.first_mut() {
                        w.used_percent = used;
                    }
                }
                Ok(None) => {}
                Err(retry_after) => {
                    self.record_rate_limit(req.now_ms, retry_after);
                }
            }
        }
        limits.source = Some(source);
        if let Err(e) = write_limits(&cursor_limits_path(&req.data_dir), &limits) {
            return CursorReport::failed(format!("could not store the reading ({e})"));
        }
        if self.hold_until_ms.is_none() {
            self.refresh_tokens(http, &cookie, req);
        }
        CursorReport {
            reading: Some(limits),
            error: None,
        }
    }

    fn record_rate_limit(&mut self, now_ms: u64, retry_after_secs: Option<u64>) -> u64 {
        let hold = retry_after_secs
            .map_or(RATE_LIMIT_HOLD_MS, |s| s.saturating_mul(1000))
            .clamp(60_000, RATE_LIMIT_MAX_MS);
        self.hold_until_ms = Some(now_ms.saturating_add(hold));
        hold
    }
}

impl CursorLimitsFetcher {
    /// Ask for the token counts with the cookie that just worked, on a click or when
    /// the last ask is [`crate::cursor_usage::USAGE_FLOOR_MS`] old. They never block
    /// the reading: a failure is logged (never with the cookie) and a 429 holds both.
    fn refresh_tokens(&mut self, http: &dyn Http, cookie: &str, req: &CursorRequest) {
        let due = self.tokens_at_ms.is_none_or(|at| {
            req.now_ms.saturating_sub(at) >= crate::cursor_usage::USAGE_FLOOR_MS || at > req.now_ms
        });
        if !req.user_action && !due {
            return;
        }
        self.tokens_at_ms = Some(req.now_ms);
        match crate::cursor_usage::refresh(http, cookie, &req.data_dir, req.now_ms) {
            Ok(()) => {}
            Err(crate::cursor_usage::FetchError::RateLimited(secs)) => {
                let hold = secs
                    .map_or(RATE_LIMIT_HOLD_MS, |s| s.saturating_mul(1000))
                    .clamp(60_000, RATE_LIMIT_MAX_MS);
                self.hold_until_ms = Some(req.now_ms + hold);
            }
            Err(crate::cursor_usage::FetchError::Failed(why)) => {
                eprintln!("yardmaster: Cursor tokens not read: {why}");
            }
        }
    }
}

/// The shares `get-current-period-usage` reports, in percent, and its cycle.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Period {
    auto: Option<f64>,
    api: Option<f64>,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
}

/// The dashboard's current-period shares, or `Ok(None)` when the ask fails or holds
/// none: they only ever refine a reading the summary already gave. `Err` signals a 429
/// with its optional `Retry-After` seconds so the caller records a hold.
fn period_usage(http: &dyn Http, cookie: &str) -> Result<Option<Period>, Option<u64>> {
    let Ok(response) = http.post(
        &Request {
            url: PERIOD_URL,
            headers: vec![
                ("Cookie", format!("WorkosCursorSessionToken={cookie}")),
                ("Origin", "https://cursor.com".to_owned()),
                ("Content-Type", "application/json".to_owned()),
                ("Accept", "application/json".to_owned()),
            ],
            timeout: TIMEOUT,
        },
        "{}",
    ) else {
        return Ok(None);
    };
    if response.status == 429 {
        return Err(response.retry_after_secs);
    }
    Ok((response.status == 200)
        .then(|| parse_period(&response.body))
        .flatten())
}

/// `{"billingCycleStart": "<ms>", "billingCycleEnd": "<ms>", "planUsage":
/// {"autoPercentUsed": 1.2, "apiPercentUsed": 0, ...}}`. Percentages are already
/// percentages; dates are milliseconds as a number or a string, or RFC 3339.
fn parse_period(json: &[u8]) -> Option<Period> {
    let v: Value = serde_json::from_slice(json).ok()?;
    let plan = v
        .get("planUsage")
        .or_else(|| v.get("usage").and_then(|u| u.get("planUsage")))?;
    let pct = |key: &str| {
        plan.get(key)
            .and_then(Value::as_f64)
            .filter(|p| p.is_finite() && *p >= 0.0)
    };
    let auto = pct("autoPercentUsed");
    let api = pct("apiPercentUsed");
    if auto.is_none() && api.is_none() {
        return None;
    }
    let date = |key: &str| {
        v.get(key).and_then(|d| match d {
            Value::Number(n) => n.as_u64(),
            Value::String(s) => s.trim().parse().ok().or_else(|| iso_ms(s)),
            _ => None,
        })
    };
    Some(Period {
        auto,
        api,
        start_ms: date("billingCycleStart"),
        end_ms: date("billingCycleEnd"),
    })
}

/// Put the dashboard's shares in `limits` in place of the summary's blended total, and
/// say whether they are the meter. They count when the summary's plan block is the
/// meter or some share is above zero (an Enterprise seat reports zeros it does not
/// meter). A personal cap or team pool the summary fell back on stays, as "On-demand".
fn apply_period(limits: &mut RateLimits, period: &Period, metered: bool, capped: bool) -> bool {
    let shares: Vec<(f64, &str)> = [(period.auto, CURSOR_MODELS), (period.api, OTHER_MODELS)]
        .into_iter()
        .filter_map(|(p, scope)| p.map(|p| (p, scope)))
        .collect();
    if shares.is_empty() || !(metered || shares.iter().any(|(p, _)| *p > 0.0)) {
        return false;
    }
    let first = limits.windows.first();
    let cycle = match (period.start_ms, period.end_ms) {
        (Some(s), Some(e)) => Some((e.saturating_sub(s) + 30_000) / 60_000)
            .filter(|m| (CYCLE_MIN..=CYCLE_MAX).contains(m)),
        _ => None,
    };
    let window_minutes = first.and_then(|w| w.window_minutes).or(cycle);
    let resets_at_ms = first
        .and_then(|w| w.resets_at_ms)
        .or(period.end_ms.filter(|_| cycle.is_some()));
    let mut windows: Vec<RateWindow> = Vec::new();
    if capped {
        windows.extend(limits.windows.first().cloned().map(|w| RateWindow {
            scope: Some(ON_DEMAND.to_owned()),
            ..w
        }));
    }
    windows.extend(shares.into_iter().map(|(used, scope)| RateWindow {
        used_percent: used.clamp(0.0, 100.0),
        window_minutes,
        resets_at_ms,
        scope: Some(scope.to_owned()),
    }));
    limits.windows = windows;
    true
}

/// The legacy request quota's share (`GET /api/usage?user=<id>`, same cookie, same
/// host), or `Ok(None)` when the plan has none or the ask fails: it only ever refines a
/// reading the summary already gave. `Err` signals a 429 with its optional `Retry-After`.
fn request_quota(http: &dyn Http, cookie: &str) -> Result<Option<f64>, Option<u64>> {
    let Some(user) = cookie_user_id(cookie) else {
        return Ok(None);
    };
    let url = format!("{REQUESTS_URL}?user={user}");
    let Ok(response) = http.get(&Request {
        url: &url,
        headers: vec![
            ("Cookie", format!("WorkosCursorSessionToken={cookie}")),
            ("Accept", "application/json".to_owned()),
        ],
        timeout: TIMEOUT,
    }) else {
        return Ok(None);
    };
    if response.status == 429 {
        return Err(response.retry_after_secs);
    }
    Ok((response.status == 200)
        .then(|| parse_requests(&response.body))
        .flatten())
}

fn http_error(response: &Response, source: CursorLimitsSource) -> String {
    let challenge = response.cf_mitigated
        || String::from_utf8_lossy(&response.body[..response.body.len().min(64 * 1024)])
            .contains("Just a moment");
    match response.status {
        403 if challenge => {
            "cursor.com asked for a browser check (Cloudflare), often on a VPN. Try again later."
                .to_owned()
        }
        // A redirect is the sign-in page: the credential was not accepted.
        401 | 403 | 300..=399 => match source {
            CursorLimitsSource::Cookie => {
                "cursor.com refused the pasted cookie. Paste a fresh one in Settings.".to_owned()
            }
            _ => "cursor.com refused Cursor's sign-in. Open Cursor and sign in again.".to_owned(),
        },
        code => format!("cursor.com answered HTTP {code}."),
    }
}

impl CursorLimitsFetcher {
    /// The cookie value (`<user id>%3A%3A<token>`) built from Cursor's own sign-in in
    /// `db`, opened with the safe-storage key first when Cursor encrypted it. The token
    /// is checked (a JWT whose subject is a plain user id) and must not expire within a
    /// minute; it is never refreshed.
    fn app_cookie(
        &mut self,
        db: &Path,
        storage: &dyn SafeStorage,
        req: &CursorRequest,
    ) -> Result<String, String> {
        let token = read_app_token(db)?.ok_or_else(|| {
            "Cursor holds no sign-in on this machine. Open Cursor and sign in.".to_owned()
        })?;
        if token.starts_with(ENCRYPTED_PREFIX) {
            let opened = self.open_sealed(&token, storage, req)?;
            return cookie_from_token(&opened, req.now_ms);
        }
        cookie_from_token(&token, req.now_ms)
    }

    /// The token inside Cursor's encrypted sign-in: with the key kept from an earlier
    /// fetch, else (when the Keychain setting allows it now) with each password the
    /// Keychain hands over. The key that worked is kept; the passwords are not.
    fn open_sealed(
        &mut self,
        sealed: &str,
        storage: &dyn SafeStorage,
        req: &CursorRequest,
    ) -> Result<String, String> {
        if let Some(key) = self.sealing_key {
            if let Some(token) = open_with_key(sealed, &key) {
                return Ok(token);
            }
            // Cursor changed its key (signed in again on a new install, say).
            self.sealing_key = None;
        }
        if !storage.supported() {
            return Err(SEALED_UNSUPPORTED.to_owned());
        }
        let wait = match (req.keychain, req.user_action) {
            (KeychainAccess::Never, _) => return Err(SEALED_NEVER.to_owned()),
            (KeychainAccess::OnClick, false) => return Err(SEALED_NEEDS_CLICK.to_owned()),
            (_, true) => KEYCHAIN_WAIT_CLICK,
            (KeychainAccess::Always, false) => KEYCHAIN_WAIT_BACKGROUND,
        };
        for password in storage.passwords(wait)? {
            let key = sealing_key(&password);
            if let Some(token) = open_with_key(sealed, &key) {
                self.sealing_key = Some(key);
                return Ok(token);
            }
        }
        Err(SEALED_UNREADABLE.to_owned())
    }
}

/// The cookie value for a plain (JWT) token; see [`CursorLimitsFetcher::app_cookie`].
fn cookie_from_token(token: &str, now_ms: u64) -> Result<String, String> {
    let claims = jwt_claims(token)
        .ok_or_else(|| "Cursor's sign-in is not in a form Yardmaster reads.".to_owned())?;
    if claims
        .expires_ms
        .is_some_and(|exp| exp <= now_ms.saturating_add(60_000))
    {
        return Err("Cursor's sign-in has expired. Open Cursor to renew it.".to_owned());
    }
    Ok(format!("{}%3A%3A{token}", claims.user_id))
}

/// Chromium's safe-storage key from its Keychain password.
fn sealing_key(password: &[u8]) -> [u8; 16] {
    crate::safe_storage::derive_key(password)
}

/// Open `cursor-safe-storage:v1:<base64>` with `key`: the decoded bytes are `v10` and
/// AES-128-CBC ciphertext (IV of 16 spaces, PKCS#7 padding) of the token. `None` when
/// the shape, the padding, or the text is wrong, which is what a wrong key gives too.
fn open_with_key(sealed: &str, key: &[u8; 16]) -> Option<String> {
    let body = sealed.strip_prefix(SEALED_PREFIX)?.trim();
    if body.len() > MAX_CREDENTIAL * 2 {
        return None;
    }
    let bytes = base64_standard(body)?;
    let plain = crate::safe_storage::decrypt_v10(&bytes, key)?;
    let text = std::str::from_utf8(&plain).ok()?.trim().trim_matches('"');
    jwt_claims(text).is_some().then(|| text.to_owned())
}

/// Decode standard base64 (`+`, `/`, `=` padding) through the base64url decoder.
fn base64_standard(text: &str) -> Option<Vec<u8>> {
    let unpadded = text.trim_end_matches('=');
    if unpadded.bytes().any(|b| b == b'-' || b == b'_') {
        return None;
    }
    let url: String = unpadded
        .chars()
        .map(|c| match c {
            '+' => '-',
            '/' => '_',
            c => c,
        })
        .collect();
    base64url(&url)
}

/// `cursorAuth/accessToken` from Cursor's state database, opened read-only. `None`
/// when the database or the key is absent.
fn read_app_token(db: &Path) -> Result<Option<String>, String> {
    if !db.is_file() {
        return Ok(None);
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let unreadable = |e: rusqlite::Error| format!("Could not read Cursor's state database ({e}).");
    let conn = Connection::open_with_flags(db, flags).map_err(unreadable)?;
    conn.busy_timeout(Duration::from_millis(500))
        .and_then(|()| conn.pragma_update(None, "query_only", true))
        .map_err(unreadable)?;
    let value: Option<rusqlite::types::Value> = conn
        .query_row(
            "SELECT value FROM ItemTable WHERE key = 'cursorAuth/accessToken' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(unreadable)?;
    let text = match value {
        Some(rusqlite::types::Value::Text(t)) => Some(t),
        Some(rusqlite::types::Value::Blob(b)) => blob_text(&b),
        _ => None,
    };
    Ok(text
        .map(|t| t.trim().trim_matches('"').to_owned())
        .filter(|t| !t.is_empty()))
}

/// A blob as text: UTF-8, or UTF-16LE (which VS Code's storage sometimes writes).
fn blob_text(bytes: &[u8]) -> Option<String> {
    if bytes.len() > MAX_CREDENTIAL * 2 {
        return None;
    }
    if !bytes.contains(&0) {
        return String::from_utf8(bytes.to_vec()).ok();
    }
    if bytes.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16(&units).ok()
}

/// What Yardmaster reads from Cursor's token: the user id and the expiry.
#[derive(Debug, PartialEq, Eq)]
struct Claims {
    user_id: String,
    expires_ms: Option<u64>,
}

/// The claims of a JWT (`header.payload.signature`, base64url). The user id is the
/// subject after its last `|` (`auth0|user_01…` → `user_01…`), letters, digits, `.`,
/// `_`, and `-` only. The signature is not checked: cursor.com does that.
fn jwt_claims(token: &str) -> Option<Claims> {
    if token.len() > MAX_CREDENTIAL || !header_ok(token) {
        return None;
    }
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|p| !p.bytes().all(base64url_byte)) {
        return None;
    }
    let payload: Value = serde_json::from_slice(&base64url(parts[1])?).ok()?;
    let subject = payload.get("sub")?.as_str()?;
    let user_id = subject.rsplit('|').next()?.trim();
    let id_ok = (1..=128).contains(&user_id.len())
        && user_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !id_ok {
        return None;
    }
    let expires_ms = payload
        .get("exp")
        .and_then(Value::as_u64)
        .map(|s| s.saturating_mul(1000));
    Some(Claims {
        user_id: user_id.to_owned(),
        expires_ms,
    })
}

fn base64url_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// Decode unpadded base64url.
fn base64url(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((acc >> bits) & 0xff).ok()?);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// A cursor.com cookie as the user may paste it: the bare value, the
/// `WorkosCursorSessionToken=…` pair, or a whole `Cookie:` header with that pair in
/// it. Returns the value with `::` written as `%3A%3A`; it must hold a user id and a
/// JWT.
fn clean_cookie(input: &str) -> Option<String> {
    let input = input.trim();
    let input = input
        .strip_prefix("Cookie:")
        .or_else(|| input.strip_prefix("cookie:"))
        .unwrap_or(input);
    let value = input
        .split(';')
        .map(str::trim)
        .find_map(|pair| pair.strip_prefix("WorkosCursorSessionToken="))
        .unwrap_or(input)
        .trim()
        .replace("%3a%3a", "%3A%3A")
        .replace("::", "%3A%3A");
    let (id, token) = value.split_once("%3A%3A")?;
    let ok = value.len() <= MAX_CREDENTIAL
        && (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && token.split('.').count() == 3
        && token.bytes().all(|b| base64url_byte(b) || b == b'.');
    ok.then_some(value)
}

/// Save a pasted cursor.com cookie (or remove it with `None`). The file is readable
/// by the user only and is written atomically.
///
/// # Errors
///
/// [`crate::Error::Io`] when the file cannot be written or removed, and
/// [`crate::Error::Invalid`] when the text holds no `WorkosCursorSessionToken`.
pub fn save_cookie(data_dir: &Path, input: Option<&str>) -> crate::Result<()> {
    let path = cookie_path(data_dir);
    let io = |source| crate::Error::Io {
        path: path.clone(),
        source,
    };
    let Some(input) = input else {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(e)),
            _ => Ok(()),
        };
    };
    let cookie = clean_cookie(input).ok_or_else(|| {
        crate::Error::Invalid(
            "That is not a cursor.com session cookie (WorkosCursorSessionToken=…).".to_owned(),
        )
    })?;
    let dir = path
        .parent()
        .ok_or_else(|| io(std::io::Error::other("no folder")))?;
    crate::claude_limits::private_dir(dir).map_err(io)?;
    let tmp = crate::fsutil::unique_temp_path(dir, "cursor-session-cookie");
    crate::claude_limits::write_private(&tmp, cookie.as_bytes()).map_err(io)?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io(e)
    })
}

/// True when a cursor.com cookie is saved (it is not read).
#[must_use]
pub fn has_cookie(data_dir: &Path) -> bool {
    cookie_path(data_dir).is_file()
}

fn read_cookie(data_dir: &Path) -> Option<String> {
    let file = std::fs::File::open(cookie_path(data_dir)).ok()?;
    let mut text = String::new();
    file.take(MAX_CREDENTIAL as u64 + 1)
        .read_to_string(&mut text)
        .ok()?;
    clean_cookie(&text)
}

/// Remove the stored reading (the user turned Cursor's limits off).
///
/// # Errors
///
/// [`crate::Error::Io`] when the file exists and cannot be removed.
pub fn forget_reading(data_dir: &Path) -> crate::Result<()> {
    let path = cursor_limits_path(data_dir);
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(crate::Error::Io { path, source: e })
        }
        _ => Ok(()),
    }
}

/// A parsed `/api/usage-summary`: the limits, and whether its `plan` block is the meter
/// (a cap or some use). Without one (Enterprise and team seats, legacy request plans)
/// the request quota may be the real meter.
#[derive(Debug)]
struct Summary {
    limits: RateLimits,
    metered: bool,
    /// The only window is the personal cap or the team pool.
    capped: bool,
}

/// `/api/usage-summary` as limits: the billing cycle's total use, then Auto and API
/// when reported. Percent fields are already percentages (0.36 is 0.36 %); without
/// them, `used / limit`. A `plan` block counts only with a cap or some use: Enterprise
/// and team seats can carry one that is all zeros while their use sits in the personal
/// cap (`overall`) or the team pool (`pooled`), which then give the share, with no Auto
/// or API window (CodexBar's `CursorEnterpriseUsageTests`, MIT, ideas only).
fn parse_summary(json: &[u8], now_ms: u64) -> Result<Summary, String> {
    let v: Value = serde_json::from_slice(json)
        .map_err(|_| "cursor.com answered with something other than usage.".to_owned())?;
    let start = v
        .get("billingCycleStart")
        .and_then(Value::as_str)
        .and_then(iso_ms);
    let end = v
        .get("billingCycleEnd")
        .and_then(Value::as_str)
        .and_then(iso_ms);
    let window_minutes = match (start, end) {
        (Some(s), Some(e)) => Some((e.saturating_sub(s) + 30_000) / 60_000)
            .filter(|m| (CYCLE_MIN..=CYCLE_MAX).contains(m)),
        _ => None,
    };
    let individual = v.get("individualUsage");
    let plan = individual.and_then(|i| i.get("plan"));
    let pct = |key: &str| {
        plan.and_then(|p| p.get(key))
            .and_then(Value::as_f64)
            .filter(|p| p.is_finite())
    };
    let auto = pct("autoPercentUsed");
    let api = pct("apiPercentUsed");
    let total_pct = pct("totalPercentUsed");
    let metered =
        ratio(plan).is_some() || [total_pct, auto, api].iter().flatten().any(|p| *p > 0.0);
    let plan_total = || {
        total_pct
            .or_else(|| auto.zip(api).map(|(a, b)| f64::midpoint(a, b)))
            .or(api)
            .or(auto)
            .or_else(|| ratio(plan))
    };
    let caps = || {
        ratio(individual.and_then(|i| i.get("overall")))
            .or_else(|| ratio(v.get("teamUsage").and_then(|t| t.get("pooled"))))
    };
    // Auto and API are shares of the plan block: shown only when it is the meter.
    let (total, scoped) = match (metered, caps()) {
        (false, Some(c)) => (Some(c), false),
        _ => (plan_total(), true),
    };
    let capped = !scoped;
    let total = match total {
        Some(t) => t,
        // A plan with nothing used yet may report no numbers at all.
        None if individual.is_some() || v.get("membershipType").is_some() => 0.0,
        None => return Err("cursor.com's answer held no usage.".to_owned()),
    };
    let window = |used: f64, scope: Option<&str>| RateWindow {
        used_percent: used.clamp(0.0, 100.0),
        window_minutes,
        resets_at_ms: end,
        scope: scope.map(str::to_owned),
    };
    // The two shares, as the dashboard shows them, replace the blend they make.
    let shares: Vec<RateWindow> = [(auto, CURSOR_MODELS), (api, OTHER_MODELS)]
        .into_iter()
        .filter_map(|(p, scope)| p.map(|p| window(p, Some(scope))))
        .collect();
    // Shares of an unmetered plan block mean nothing (an Enterprise seat's zeros).
    let windows = if metered && !shares.is_empty() {
        shares
    } else {
        vec![window(total, None)]
    };
    Ok(Summary {
        limits: RateLimits {
            at_ms: now_ms,
            plan: v
                .get("membershipType")
                .and_then(Value::as_str)
                .and_then(plan_name),
            windows,
            source: None,
            resets: None,
        },
        metered,
        capped,
    })
}

/// `used / limit` as a percentage of a `{used, limit}` block with a positive limit.
fn ratio(block: Option<&Value>) -> Option<f64> {
    let block = block?;
    let used = block.get("used").and_then(Value::as_f64)?;
    let limit = block.get("limit").and_then(Value::as_f64)?;
    (limit > 0.0 && used.is_finite() && limit.is_finite()).then(|| used / limit * 100.0)
}

/// The share of a legacy request quota from `/api/usage?user=…`
/// (`{"gpt-4":{"numRequests":347,"maxRequestUsage":500}}`), when the plan has one (a
/// positive `maxRequestUsage`). CodexBar's `CursorRequestUsage`, MIT, ideas only.
fn parse_requests(json: &[u8]) -> Option<f64> {
    let v: Value = serde_json::from_slice(json).ok()?;
    let model = v.get("gpt-4")?;
    let limit = model.get("maxRequestUsage").and_then(Value::as_f64)?;
    let used = model
        .get("numRequestsTotal")
        .or_else(|| model.get("numRequests"))
        .and_then(Value::as_f64)?;
    (limit > 0.0 && limit.is_finite() && used.is_finite() && used >= 0.0)
        .then(|| (used / limit * 100.0).clamp(0.0, 100.0))
}

/// The user id at the start of a cookie value (`<user id>%3A%3A<token>`): letters,
/// digits, `.`, `_`, and `-` only, so it is safe in a query string.
fn cookie_user_id(cookie: &str) -> Option<&str> {
    let (id, _) = cookie.split_once("%3A%3A")?;
    ((1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')))
    .then_some(id)
}

/// `pro_plus` → `Pro+`; unknown names are dropped.
fn plan_name(membership: &str) -> Option<String> {
    let name = match membership
        .trim()
        .to_ascii_lowercase()
        .replace('-', "_")
        .as_str()
    {
        "free" => "Free",
        "free_trial" | "trial" => "Trial",
        "pro" => "Pro",
        "pro_plus" | "proplus" => "Pro+",
        "ultra" => "Ultra",
        "business" | "team" => "Business",
        "enterprise" => "Enterprise",
        _ => return None,
    };
    Some(name.to_owned())
}

fn iso_ms(text: &str) -> Option<u64> {
    let t = chrono::DateTime::parse_from_rfc3339(text.trim()).ok()?;
    u64::try_from(t.timestamp_millis()).ok()
}

/// Cursor's last reading under `data_dir`, checked again on the way in (finite
/// percentages clamped to 0–100, a month-long window, known scopes and plan names).
/// `None` when there is none.
#[must_use]
pub fn cursor_limits(data_dir: &Path) -> Option<RateLimits> {
    let file = std::fs::File::open(cursor_limits_path(data_dir)).ok()?;
    let mut buf = Vec::new();
    file.take(STORED_MAX_BYTES + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > STORED_MAX_BYTES {
        return None;
    }
    let stored: RateLimits = serde_json::from_slice(&buf).ok()?;
    // Readings from before 2026-12-05 named the shares "Auto" and "API" beside a
    // blended total.
    let renamed = |w: RateWindow| RateWindow {
        scope: w.scope.map(|s| match s.as_str() {
            "Auto" => CURSOR_MODELS.to_owned(),
            "API" => OTHER_MODELS.to_owned(),
            _ => s,
        }),
        ..w
    };
    let mut windows: Vec<RateWindow> = stored.windows.into_iter().map(renamed).collect();
    if windows
        .iter()
        .any(|w| matches!(w.scope.as_deref(), Some(CURSOR_MODELS | OTHER_MODELS)))
    {
        windows.retain(|w| w.scope.is_some());
    }
    let windows: Vec<RateWindow> = windows
        .into_iter()
        .filter(|w| w.used_percent.is_finite())
        .filter(|w| {
            w.window_minutes
                .is_none_or(|m| (CYCLE_MIN..=CYCLE_MAX).contains(&m))
        })
        .filter(|w| w.scope.as_deref().is_none_or(|s| SCOPES.contains(&s)))
        .map(|w| RateWindow {
            used_percent: w.used_percent.clamp(0.0, 100.0),
            ..w
        })
        .collect();
    let source = stored
        .source
        .filter(|s| matches!(s, LimitSource::Oauth | LimitSource::Web));
    (!windows.is_empty() && source.is_some()).then(|| RateLimits {
        at_ms: stored.at_ms,
        plan: stored.plan.filter(|p| PLANS.contains(&p.as_str())),
        windows,
        source,
        resets: None,
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const NOW: u64 = 1_763_000_000_000;

    /// A request as the fake saw it: URL and headers.
    type Seen = (String, Vec<(&'static str, String)>);

    #[derive(Default)]
    struct FakeHttp {
        answers: RefCell<Vec<Response>>,
        seen: RefCell<Vec<Seen>>,
        /// Answers to POSTs, apart from the GETs so their counts stay as they were.
        posts: RefCell<Vec<Response>>,
        posts_seen: RefCell<Vec<(Seen, String)>>,
    }

    impl Http for FakeHttp {
        fn get(&self, request: &Request<'_>) -> Result<Response, String> {
            self.seen
                .borrow_mut()
                .push((request.url.to_owned(), request.headers.clone()));
            let mut answers = self.answers.borrow_mut();
            if answers.is_empty() {
                return Err("offline".to_owned());
            }
            Ok(answers.remove(0))
        }

        fn post(&self, request: &Request<'_>, body: &str) -> Result<Response, String> {
            self.posts_seen.borrow_mut().push((
                (request.url.to_owned(), request.headers.clone()),
                body.to_owned(),
            ));
            let mut posts = self.posts.borrow_mut();
            if posts.is_empty() {
                return Err("offline".to_owned());
            }
            Ok(posts.remove(0))
        }
    }

    /// A Keychain stand-in: hand-made passwords, and a count of the reads asked of it.
    struct FakeKeychain {
        supported: bool,
        passwords: Vec<Vec<u8>>,
        reads: std::cell::Cell<u32>,
    }

    impl Default for FakeKeychain {
        fn default() -> Self {
            Self {
                supported: true,
                passwords: Vec::new(),
                reads: std::cell::Cell::new(0),
            }
        }
    }

    impl SafeStorage for FakeKeychain {
        fn supported(&self) -> bool {
            self.supported
        }

        fn passwords(&self, _wait: Duration) -> Result<Vec<Vec<u8>>, String> {
            self.reads.set(self.reads.get() + 1);
            if self.passwords.is_empty() {
                return Err("no key".to_owned());
            }
            Ok(self.passwords.clone())
        }
    }

    /// `token` sealed the way Cursor 3.27+ stores it, under a hand-made password.
    fn seal(token: &str, password: &[u8]) -> String {
        let bytes = crate::safe_storage::seal_v10(token.as_bytes(), password);
        let mut b64: String = b64url(&bytes)
            .chars()
            .map(|c| match c {
                '-' => '+',
                '_' => '/',
                c => c,
            })
            .collect();
        while b64.len() % 4 != 0 {
            b64.push('=');
        }
        format!("{SEALED_PREFIX}{b64}")
    }

    fn answer(status: u16, body: &str) -> Response {
        Response {
            status,
            retry_after_secs: None,
            cf_mitigated: false,
            body: body.as_bytes().to_vec(),
        }
    }

    fn b64url(bytes: &[u8]) -> String {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |acc, (i, b)| acc | u32::from(*b) << (16 - 8 * i));
            let chars = chunk.len() + 1;
            for i in 0..chars {
                out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
            }
        }
        out
    }

    /// A hand-made token (not a real one): a fake header, the claims, a fake
    /// signature.
    fn token(sub: &str, exp_s: u64) -> String {
        let payload = format!(r#"{{"sub":"{sub}","exp":{exp_s}}}"#);
        format!(
            "{}.{}.{}",
            b64url(br#"{"alg":"HS256","typ":"JWT"}"#),
            b64url(payload.as_bytes()),
            b64url(b"not-a-signature")
        )
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ym-cursor-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn state_db(user_dir: &Path, value: Option<rusqlite::types::Value>) {
        let db = state_db_path(user_dir);
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, value BLOB);",
        )
        .unwrap();
        if let Some(value) = value {
            conn.execute(
                "INSERT INTO ItemTable VALUES ('cursorAuth/accessToken', ?1)",
                [value],
            )
            .unwrap();
        }
    }

    const SUMMARY: &str = r#"{
        "billingCycleStart":"2026-10-13T00:00:00.000Z",
        "billingCycleEnd":"2026-11-13T00:00:00.000Z",
        "membershipType":"pro_plus",
        "individualUsage":{"plan":{"used":1200,"limit":6000,"autoPercentUsed":12.5,"apiPercentUsed":0.36,"totalPercentUsed":20.0},
                           "onDemand":{"used":500,"limit":2000}}
    }"#;

    #[test]
    fn jwt_claims_take_the_user_id_after_the_bar() {
        let t = token("auth0|user_01ABC-def.9", 2_000_000_000);
        let c = jwt_claims(&t).unwrap();
        assert_eq!(c.user_id, "user_01ABC-def.9");
        assert_eq!(c.expires_ms, Some(2_000_000_000_000));
        // Odd characters in the subject, or something other than a JWT, give nothing.
        assert!(jwt_claims(&token("auth0|user;evil", 2_000_000_000)).is_none());
        assert!(jwt_claims("only.two").is_none());
        assert!(jwt_claims("a.b\".c").is_none());
        assert_eq!(base64url("aGk").unwrap(), b"hi");
        assert!(base64url("a=b").is_none());
    }

    #[test]
    fn the_summary_becomes_the_two_monthly_shares_the_dashboard_shows() {
        let l = parse_summary(SUMMARY.as_bytes(), NOW).unwrap().limits;
        assert_eq!(l.plan.as_deref(), Some("Pro+"));
        assert_eq!(l.windows.len(), 2, "the shares replace the blend they make");
        let cursor = &l.windows[0];
        assert!((cursor.used_percent - 12.5).abs() < 1e-9);
        assert_eq!(cursor.window_minutes, Some(31 * DAY_MINUTES));
        assert_eq!(cursor.resets_at_ms, iso_ms("2026-11-13T00:00:00Z"));
        assert_eq!(cursor.scope.as_deref(), Some(CURSOR_MODELS));
        assert_eq!(l.windows[1].scope.as_deref(), Some(OTHER_MODELS));
        assert!((l.windows[1].used_percent - 0.36).abs() < 1e-9);
        assert!(l.resets.is_none());
        // Only a total: one unscoped window.
        let total = r#"{"membershipType":"pro","individualUsage":{"plan":{"totalPercentUsed":4}}}"#;
        let l = parse_summary(total.as_bytes(), NOW).unwrap().limits;
        assert_eq!(l.windows.len(), 1);
        assert_eq!(l.windows[0].scope, None);
    }

    #[test]
    fn without_percentages_the_caps_give_the_share() {
        let l = parse_summary(
            br#"{"individualUsage":{"overall":{"used":250,"limit":1000}},"membershipType":"enterprise"}"#,
            NOW,
        )
        .unwrap()
        .limits;
        assert!((l.windows[0].used_percent - 25.0).abs() < 1e-9);
        assert_eq!(l.windows[0].window_minutes, None);
        assert_eq!(l.plan.as_deref(), Some("Enterprise"));
        let l = parse_summary(br#"{"membershipType":"free","individualUsage":{}}"#, NOW)
            .unwrap()
            .limits;
        assert!(l.windows[0].used_percent.abs() < 1e-9);
        assert!(parse_summary(b"{}", NOW).is_err());
        assert!(parse_summary(b"<html>", NOW).is_err());
        // Over the limit still shows as full; an unknown plan name is dropped.
        let l = parse_summary(
            br#"{"membershipType":"mystery","individualUsage":{"plan":{"totalPercentUsed":140}}}"#,
            NOW,
        )
        .unwrap()
        .limits;
        assert!((l.windows[0].used_percent - 100.0).abs() < 1e-9);
        assert_eq!(l.plan, None);
    }

    /// An Enterprise seat: a `plan` block of zeros, the use in the personal cap.
    const ENTERPRISE: &str = r#"{
        "billingCycleStart":"2026-11-26T00:00:00.000Z",
        "billingCycleEnd":"2026-12-26T00:00:00.000Z",
        "membershipType":"enterprise","limitType":"team",
        "individualUsage":{"plan":{"enabled":true,"used":0,"limit":0,"autoPercentUsed":0,"apiPercentUsed":0,"totalPercentUsed":0},
                           "overall":{"enabled":true,"used":7384,"limit":10000}},
        "teamUsage":{"pooled":{"enabled":true,"used":12725135,"limit":28122000}}
    }"#;

    #[test]
    fn an_empty_plan_block_gives_way_to_the_personal_cap_then_the_pool() {
        let s = parse_summary(ENTERPRISE.as_bytes(), NOW).unwrap();
        assert!(!s.metered);
        assert_eq!(
            s.limits.windows.len(),
            1,
            "no Auto or API shares of an empty plan"
        );
        assert!((s.limits.windows[0].used_percent - 73.84).abs() < 1e-9);
        assert_eq!(s.limits.windows[0].window_minutes, Some(30 * DAY_MINUTES));
        let pooled = ENTERPRISE.replace(
            r#""overall":{"enabled":true,"used":7384,"limit":10000}"#,
            r#""x":{}"#,
        );
        let s = parse_summary(pooled.as_bytes(), NOW).unwrap();
        assert!((s.limits.windows[0].used_percent - 45.249).abs() < 1e-3);
        // Nothing but zeros: still a reading, and the request quota may be the meter.
        let zeros = r#"{"membershipType":"enterprise","individualUsage":{"plan":{"used":0,"limit":0,"autoPercentUsed":0,"apiPercentUsed":0,"totalPercentUsed":0}}}"#;
        let s = parse_summary(zeros.as_bytes(), NOW).unwrap();
        assert!(!s.metered);
        assert_eq!(s.limits.windows.len(), 1, "no shares of an unmetered plan");
        assert_eq!(s.limits.windows[0].scope, None);
        assert!(s.limits.windows[0].used_percent.abs() < 1e-9);
        // A Pro plan with nothing used yet has a cap: its zeros are real.
        let fresh = r#"{"membershipType":"pro","individualUsage":{"plan":{"used":0,"limit":2000,"autoPercentUsed":0,"apiPercentUsed":0,"totalPercentUsed":0},"overall":{"used":5,"limit":10}}}"#;
        let s = parse_summary(fresh.as_bytes(), NOW).unwrap();
        assert!(s.metered);
        assert!(s.limits.windows[0].used_percent.abs() < 1e-9);
        assert!(parse_summary(SUMMARY.as_bytes(), NOW).unwrap().metered);
    }

    #[test]
    fn a_request_quota_reads_its_share() {
        let r = parse_requests(br#"{"gpt-4":{"numRequests":347,"maxRequestUsage":500},"startOfMonth":"2026-11-26T00:00:00.000Z"}"#);
        assert!((r.unwrap() - 69.4).abs() < 1e-9);
        let r = parse_requests(
            br#"{"gpt-4":{"numRequests":10,"numRequestsTotal":600,"maxRequestUsage":500}}"#,
        );
        assert!((r.unwrap() - 100.0).abs() < 1e-9);
        assert!(parse_requests(br#"{"gpt-4":{"numRequests":3,"maxRequestUsage":null}}"#).is_none());
        assert!(parse_requests(br#"{"gpt-4":{"numRequests":3,"maxRequestUsage":0}}"#).is_none());
        assert!(parse_requests(b"{}").is_none());
        assert_eq!(
            cookie_user_id("user_01A-b.c%3A%3Aa.b.c"),
            Some("user_01A-b.c")
        );
        assert_eq!(cookie_user_id("us&er%3A%3Aa.b.c"), None);
        assert_eq!(cookie_user_id("a.b.c"), None);
    }

    #[test]
    fn the_dashboards_period_shares_win_over_an_empty_summary() {
        let dir = temp("period");
        let cookie = format!(
            "user_01ABC%3A%3A{}",
            token("auth0|user_01ABC", 2_000_000_000)
        );
        save_cookie(&dir, Some(&cookie)).unwrap();
        let mut req = CursorRequest {
            source: CursorLimitsSource::Cookie,
            data_dir: dir.clone(),
            user_dir: None,
            now_ms: NOW,
            keychain: KeychainAccess::Never,
            user_action: true,
        };
        // An Enterprise seat: the summary meters nothing but the personal cap; the
        // dashboard's period says 1 % of Cursor models.
        let period = r#"{"billingCycleStart":"1795996800000","billingCycleEnd":"1798588800000","planUsage":{"totalSpend":12,"autoPercentUsed":1.04,"apiPercentUsed":0,"totalPercentUsed":0.52},"spendLimitUsage":{}}"#;
        let http = FakeHttp::default();
        http.answers.borrow_mut().push(answer(200, ENTERPRISE));
        http.posts.borrow_mut().push(answer(200, period));
        let mut f = CursorLimitsFetcher::new();
        let l = f
            .fetch_with(&http, &FakeKeychain::default(), &req)
            .reading
            .unwrap();
        let scopes: Vec<_> = l.windows.iter().map(|w| w.scope.as_deref()).collect();
        assert_eq!(
            scopes,
            [Some(ON_DEMAND), Some(CURSOR_MODELS), Some(OTHER_MODELS)]
        );
        assert!((l.windows[0].used_percent - 73.84).abs() < 1e-9);
        assert!((l.windows[1].used_percent - 1.04).abs() < 1e-9);
        assert_eq!(l.windows[1].window_minutes, Some(30 * DAY_MINUTES));
        assert_eq!(l.windows[1].resets_at_ms, iso_ms("2026-12-26T00:00:00Z"));
        assert_eq!(http.seen.borrow().len(), 1, "metered now: no request quota");
        let posts = http.posts_seen.borrow();
        assert_eq!(posts[0].0 .0, PERIOD_URL);
        assert_eq!(posts[0].1, "{}");
        assert!(posts[0]
            .0
             .1
            .iter()
            .any(|(k, v)| *k == "Origin" && v == "https://cursor.com"));
        assert!(posts[0]
            .0
             .1
            .iter()
            .any(|(k, v)| *k == "Cookie" && v.ends_with(&cookie)));
        // The click also asked for the token counts, with the same cookie.
        assert_eq!(posts.len(), 2);
        assert_eq!(
            posts[1].0 .0,
            "https://cursor.com/api/dashboard/get-filtered-usage-events"
        );
        drop(posts);
        assert_eq!(cursor_limits(&dir).unwrap().windows.len(), 3);

        // A period of zeros on an unmetered seat, or one that is not JSON, changes
        // nothing; the request quota is asked as before.
        let zeros = r#"{"planUsage":{"autoPercentUsed":0,"apiPercentUsed":0}}"#;
        for body in [zeros, "<html>", r#"{"planUsage":{}}"#] {
            let http = FakeHttp::default();
            http.answers
                .borrow_mut()
                .extend([answer(200, ENTERPRISE), answer(500, "")]);
            http.posts.borrow_mut().push(answer(200, body));
            req.user_action = false;
            req.now_ms += 60_000;
            let l = f
                .fetch_with(&http, &FakeKeychain::default(), &req)
                .reading
                .unwrap();
            assert_eq!(l.windows.len(), 1, "{body}");
            assert_eq!(l.windows[0].scope, None);
            assert!((l.windows[0].used_percent - 73.84).abs() < 1e-9);
            assert_eq!(http.seen.borrow().len(), 2, "the request quota is asked");
            // Not a click and asked a minute ago: no token fetch.
            assert_eq!(http.posts_seen.borrow().len(), 1);
        }
        // A metered summary takes the period's newer shares, without the blend.
        let http = FakeHttp::default();
        http.answers.borrow_mut().push(answer(200, SUMMARY));
        http.posts.borrow_mut().push(answer(
            200,
            r#"{"planUsage":{"autoPercentUsed":14,"apiPercentUsed":1}}"#,
        ));
        let l = f
            .fetch_with(&http, &FakeKeychain::default(), &req)
            .reading
            .unwrap();
        assert_eq!(l.windows.len(), 2);
        assert!((l.windows[0].used_percent - 14.0).abs() < 1e-9);
        assert_eq!(l.windows[0].window_minutes, Some(31 * DAY_MINUTES));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn without_a_plan_meter_the_request_quota_is_asked_and_wins() {
        let dir = temp("requests");
        let cookie = format!(
            "user_01ABC%3A%3A{}",
            token("auth0|user_01ABC", 2_000_000_000)
        );
        save_cookie(&dir, Some(&cookie)).unwrap();
        let req = CursorRequest {
            source: CursorLimitsSource::Cookie,
            data_dir: dir.clone(),
            user_dir: None,
            now_ms: NOW,
            keychain: KeychainAccess::Never,
            user_action: false,
        };
        let zeros = r#"{"billingCycleStart":"2026-11-26T00:00:00.000Z","billingCycleEnd":"2026-12-26T00:00:00.000Z","membershipType":"enterprise","individualUsage":{"plan":{"used":0,"limit":0,"autoPercentUsed":0,"apiPercentUsed":0,"totalPercentUsed":0}}}"#;
        let http = FakeHttp::default();
        http.answers.borrow_mut().extend([
            answer(200, zeros),
            answer(
                200,
                r#"{"gpt-4":{"numRequests":347,"maxRequestUsage":500}}"#,
            ),
        ]);
        let mut f = CursorLimitsFetcher::new();
        let report = f.fetch_with(&http, &FakeKeychain::default(), &req);
        let l = report.reading.unwrap();
        assert_eq!(l.windows.len(), 1);
        assert!((l.windows[0].used_percent - 69.4).abs() < 1e-9);
        let seen = http.seen.borrow();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[1].0, "https://cursor.com/api/usage?user=user_01ABC");
        assert!(seen[1]
            .1
            .iter()
            .any(|(k, v)| *k == "Cookie" && v.ends_with(&cookie)));
        drop(seen);
        // A failed or empty request quota keeps the summary's reading.
        let http = FakeHttp::default();
        http.answers
            .borrow_mut()
            .extend([answer(200, zeros), answer(500, "")]);
        let l = f
            .fetch_with(&http, &FakeKeychain::default(), &req)
            .reading
            .unwrap();
        assert_eq!(l.windows.len(), 1);
        // A metered plan never asks for it.
        let http = FakeHttp::default();
        http.answers.borrow_mut().push(answer(200, SUMMARY));
        assert!(f
            .fetch_with(&http, &FakeKeychain::default(), &req)
            .reading
            .is_some());
        assert_eq!(http.seen.borrow().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_app_sign_in_is_read_from_cursors_database() {
        let dir = temp("app");
        let user = dir.join("User");
        let t = token("google-oauth2|user_42", NOW / 1000 + 3600);
        state_db(
            &user,
            Some(rusqlite::types::Value::Text(format!("\"{t}\""))),
        );
        let data = dir.join("data");
        let http = FakeHttp::default();
        http.answers.borrow_mut().push(answer(200, SUMMARY));
        let mut f = CursorLimitsFetcher::new();
        let req = CursorRequest {
            source: CursorLimitsSource::App,
            data_dir: data.clone(),
            user_dir: Some(user.clone()),
            now_ms: NOW,
            keychain: KeychainAccess::OnClick,
            user_action: true,
        };
        let report = f.fetch_with(&http, &FakeKeychain::default(), &req);
        assert_eq!(report.error, None);
        let reading = report.reading.unwrap();
        assert_eq!(reading.source, Some(LimitSource::Oauth));
        let seen = http.seen.borrow();
        assert_eq!(seen[0].0, USAGE_URL);
        let cookie = &seen[0].1.iter().find(|(n, _)| *n == "Cookie").unwrap().1;
        assert_eq!(
            cookie,
            &format!("WorkosCursorSessionToken=user_42%3A%3A{t}")
        );
        // Stored and read back, the stored file holds no credential.
        let stored = std::fs::read_to_string(cursor_limits_path(&data)).unwrap();
        assert!(!stored.contains(&t) && !stored.contains("user_42"));
        assert_eq!(cursor_limits(&data), Some(reading));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_sealed_sign_in_is_opened_with_the_keychain_key_on_a_click() {
        let dir = temp("sealed");
        let user = dir.join("User");
        let t = token("auth0|user_9", NOW / 1000 + 3600);
        let sealed = seal(&t, b"hand-made-password");
        state_db(&user, Some(rusqlite::types::Value::Text(sealed.clone())));
        let mut req = CursorRequest {
            source: CursorLimitsSource::App,
            data_dir: dir.join("data"),
            user_dir: Some(user),
            now_ms: NOW,
            keychain: KeychainAccess::OnClick,
            user_action: false,
        };
        let keychain = FakeKeychain {
            passwords: vec![b"wrong".to_vec(), b"hand-made-password".to_vec()],
            ..FakeKeychain::default()
        };
        let http = FakeHttp::default();
        let mut f = CursorLimitsFetcher::new();
        // In the background, "On click" asks nothing of the Keychain and sends nothing.
        let r = f.fetch_with(&http, &keychain, &req);
        assert_eq!(r.error.as_deref(), Some(SEALED_NEEDS_CLICK));
        assert!(r.needs_click());
        assert_eq!(keychain.reads.get(), 0);
        assert!(http.seen.borrow().is_empty(), "{:?}", http.seen.borrow());
        // A click reads it once; the key that opens the token is kept.
        req.user_action = true;
        http.answers.borrow_mut().push(answer(200, SUMMARY));
        assert_eq!(f.fetch_with(&http, &keychain, &req).error, None);
        let cookie = http.seen.borrow()[0]
            .1
            .iter()
            .find(|(n, _)| *n == "Cookie")
            .unwrap()
            .1
            .clone();
        assert_eq!(cookie, format!("WorkosCursorSessionToken=user_9%3A%3A{t}"));
        // Later background fetches use the kept key without asking again.
        req.user_action = false;
        http.answers.borrow_mut().push(answer(200, SUMMARY));
        assert_eq!(f.fetch_with(&http, &keychain, &req).error, None);
        assert_eq!(keychain.reads.get(), 1);
        // The key is not shown in debug output, and Never drops it.
        assert!(format!("{f:?}").contains("<in memory>"));
        req.keychain = KeychainAccess::Never;
        let r = f.fetch_with(&http, &keychain, &req);
        assert_eq!(r.error.as_deref(), Some(SEALED_NEVER));
        assert!(f.sealing_key.is_none());
        assert_eq!(keychain.reads.get(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_sealed_sign_in_without_the_right_key_sends_nothing() {
        let t = token("auth0|user_9", NOW / 1000 + 3600);
        let sealed = seal(&t, b"hand-made-password");
        assert_eq!(
            open_with_key(&sealed, &sealing_key(b"hand-made-password")).as_deref(),
            Some(t.as_str())
        );
        assert!(open_with_key(&sealed, &sealing_key(b"other")).is_none());
        // Cut short, re-tagged, or not base64: nothing comes out.
        assert!(open_with_key(&sealed[..sealed.len() - 8], &sealing_key(b"x")).is_none());
        assert!(open_with_key("cursor-safe-storage:v1:djEwAAAA", &sealing_key(b"x")).is_none());
        assert!(open_with_key("cursor-safe-storage:v1:!!", &sealing_key(b"x")).is_none());
        let dir = temp("sealed-wrong");
        let user = dir.join("User");
        state_db(&user, Some(rusqlite::types::Value::Text(sealed)));
        let mut req = CursorRequest {
            source: CursorLimitsSource::App,
            data_dir: dir.join("data"),
            user_dir: Some(user),
            now_ms: NOW,
            keychain: KeychainAccess::Always,
            user_action: false,
        };
        let http = FakeHttp::default();
        let wrong = FakeKeychain {
            passwords: vec![b"other".to_vec()],
            ..FakeKeychain::default()
        };
        let r = CursorLimitsFetcher::new().fetch_with(&http, &wrong, &req);
        assert_eq!(r.error.as_deref(), Some(SEALED_UNREADABLE));
        // A refusal says so; a system without a Keychain points at Cookie.
        req.user_action = true;
        let refused = FakeKeychain::default();
        let r = CursorLimitsFetcher::new().fetch_with(&http, &refused, &req);
        assert_eq!(r.error.as_deref(), Some("no key"));
        let elsewhere = FakeKeychain {
            supported: false,
            ..FakeKeychain::default()
        };
        let r = CursorLimitsFetcher::new().fetch_with(&http, &elsewhere, &req);
        assert_eq!(r.error.as_deref(), Some(SEALED_UNSUPPORTED));
        assert_eq!(elsewhere.reads.get(), 0);
        assert!(http.seen.borrow().is_empty(), "{:?}", http.seen.borrow());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_expired_or_missing_sign_in_sends_nothing() {
        let dir = temp("expired");
        let user = dir.join("User");
        let req = CursorRequest {
            source: CursorLimitsSource::App,
            data_dir: dir.join("data"),
            user_dir: Some(user.clone()),
            now_ms: NOW,
            keychain: KeychainAccess::OnClick,
            user_action: true,
        };
        let http = FakeHttp::default();
        let mut f = CursorLimitsFetcher::new();
        let r = f.fetch_with(&http, &FakeKeychain::default(), &req);
        assert!(r.error.unwrap().contains("no sign-in"));
        state_db(&user, None);
        assert!(f
            .fetch_with(&http, &FakeKeychain::default(), &req)
            .error
            .unwrap()
            .contains("no sign-in"));
        std::fs::remove_dir_all(&user).unwrap();
        let t = token("auth0|user_1", NOW / 1000 + 30);
        // Stored as UTF-16LE, the way some VS Code builds write it.
        let utf16: Vec<u8> = t.encode_utf16().flat_map(u16::to_le_bytes).collect();
        state_db(&user, Some(rusqlite::types::Value::Blob(utf16)));
        assert!(f
            .fetch_with(&http, &FakeKeychain::default(), &req)
            .error
            .unwrap()
            .contains("expired"));
        assert!(http.seen.borrow().is_empty(), "{:?}", http.seen.borrow());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_pasted_cookie_is_cleaned_kept_private_and_sent() {
        let dir = temp("cookie");
        let t = token("auth0|user_7", NOW / 1000 + 3600);
        assert!(save_cookie(&dir, Some("hello")).is_err());
        assert!(!has_cookie(&dir));
        save_cookie(
            &dir,
            Some(&format!(
                "Cookie: a=b; WorkosCursorSessionToken=user_7::{t}; c=d"
            )),
        )
        .unwrap();
        assert!(has_cookie(&dir));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(cookie_path(&dir))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(read_cookie(&dir), Some(format!("user_7%3A%3A{t}")));
        let http = FakeHttp::default();
        http.answers.borrow_mut().push(answer(401, "{}"));
        let mut f = CursorLimitsFetcher::new();
        let req = CursorRequest {
            source: CursorLimitsSource::Cookie,
            data_dir: dir.clone(),
            user_dir: None,
            now_ms: NOW,
            keychain: KeychainAccess::OnClick,
            user_action: true,
        };
        let r = f.fetch_with(&http, &FakeKeychain::default(), &req);
        assert!(r.error.unwrap().contains("pasted cookie"));
        assert!(cursor_limits(&dir).is_none());
        save_cookie(&dir, None).unwrap();
        assert!(!has_cookie(&dir));
        assert!(clean_cookie("user_7%3A%3Anot-a-jwt").is_none());
        assert!(clean_cookie("us\"er%3A%3Aa.b.c").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_429_holds_the_source_and_off_sends_nothing() {
        let dir = temp("hold");
        save_cookie(&dir, Some(&format!("user_7%3A%3A{}", token("x|user_7", 0)))).unwrap();
        let http = FakeHttp::default();
        http.answers.borrow_mut().push(Response {
            retry_after_secs: Some(600),
            ..answer(429, "")
        });
        let mut f = CursorLimitsFetcher::new();
        let mut req = CursorRequest {
            source: CursorLimitsSource::Cookie,
            data_dir: dir.clone(),
            user_dir: None,
            now_ms: NOW,
            keychain: KeychainAccess::OnClick,
            user_action: true,
        };
        assert!(f
            .fetch_with(&http, &FakeKeychain::default(), &req)
            .error
            .unwrap()
            .contains("10 min"));
        req.now_ms += 60_000;
        assert!(f
            .fetch_with(&http, &FakeKeychain::default(), &req)
            .error
            .unwrap()
            .contains("9 more min"));
        assert_eq!(http.seen.borrow().len(), 1);
        req.source = CursorLimitsSource::Off;
        req.now_ms += RATE_LIMIT_MAX_MS;
        assert!(f
            .fetch_with(&http, &FakeKeychain::default(), &req)
            .error
            .is_some());
        assert_eq!(http.seen.borrow().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_429_from_period_usage_or_request_quota_records_a_hold() {
        // 1. 429 from period_usage (POST) records a hold and skips refresh_tokens.
        let dir = temp("hold-period");
        save_cookie(&dir, Some(&format!("user_7%3A%3A{}", token("x|user_7", 0)))).unwrap();
        let http = FakeHttp::default();
        http.answers.borrow_mut().push(answer(200, SUMMARY));
        http.posts.borrow_mut().push(Response {
            retry_after_secs: Some(300),
            ..answer(429, "")
        });
        let mut f = CursorLimitsFetcher::new();
        let mut req = CursorRequest {
            source: CursorLimitsSource::Cookie,
            data_dir: dir.clone(),
            user_dir: None,
            now_ms: NOW,
            keychain: KeychainAccess::OnClick,
            user_action: true,
        };
        let r = f.fetch_with(&http, &FakeKeychain::default(), &req);
        assert!(r.reading.is_some());
        assert_eq!(http.seen.borrow().len(), 1);
        assert_eq!(http.posts_seen.borrow().len(), 1);
        req.now_ms += 60_000;
        let held = f.fetch_with(&http, &FakeKeychain::default(), &req);
        assert!(held.error.unwrap().contains("4 more min"));
        assert_eq!(http.seen.borrow().len(), 1);
        assert_eq!(http.posts_seen.borrow().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();

        // 2. 429 from request_quota (GET on an unmetered summary) records a hold too.
        let dir = temp("hold-quota");
        save_cookie(&dir, Some(&format!("user_7%3A%3A{}", token("x|user_7", 0)))).unwrap();
        let http = FakeHttp::default();
        http.answers.borrow_mut().push(answer(200, ENTERPRISE));
        http.answers.borrow_mut().push(Response {
            retry_after_secs: Some(300),
            ..answer(429, "")
        });
        let mut f = CursorLimitsFetcher::new();
        let mut req = CursorRequest {
            source: CursorLimitsSource::Cookie,
            data_dir: dir.clone(),
            user_dir: None,
            now_ms: NOW,
            keychain: KeychainAccess::OnClick,
            user_action: true,
        };
        let r = f.fetch_with(&http, &FakeKeychain::default(), &req);
        assert!(r.reading.is_some());
        assert_eq!(http.seen.borrow().len(), 2);
        req.now_ms += 60_000;
        let held = f.fetch_with(&http, &FakeKeychain::default(), &req);
        assert!(held.error.unwrap().contains("4 more min"));
        assert_eq!(http.seen.borrow().len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_stored_reading_is_checked_on_the_way_in() {
        let dir = temp("stored");
        let mut l = parse_summary(SUMMARY.as_bytes(), NOW).unwrap().limits;
        // No source: not a reading this module wrote.
        write_limits(&cursor_limits_path(&dir), &l).unwrap();
        assert!(cursor_limits(&dir).is_none());
        l.source = Some(LimitSource::Web);
        l.windows[0].scope = Some("<script>".to_owned());
        l.windows[1].window_minutes = Some(300);
        l.plan = Some("Gold".to_owned());
        write_limits(&cursor_limits_path(&dir), &l).unwrap();
        assert!(cursor_limits(&dir).is_none(), "nothing valid is left");
        // A reading from before the rename: a blend, then Auto and API.
        let old = |scope: Option<&str>, used: f64| RateWindow {
            used_percent: used,
            window_minutes: Some(30 * DAY_MINUTES),
            resets_at_ms: None,
            scope: scope.map(str::to_owned),
        };
        l.windows = vec![
            old(None, 6.0),
            old(Some("Auto"), 12.0),
            old(Some("API"), 150.0),
        ];
        l.plan = Some("Pro".to_owned());
        write_limits(&cursor_limits_path(&dir), &l).unwrap();
        let back = cursor_limits(&dir).unwrap();
        assert_eq!(
            back.windows.len(),
            2,
            "the blend goes once the shares are named"
        );
        assert_eq!(back.windows[0].scope.as_deref(), Some(CURSOR_MODELS));
        assert_eq!(back.windows[1].scope.as_deref(), Some(OTHER_MODELS));
        assert!((back.windows[1].used_percent - 100.0).abs() < 1e-9);
        assert_eq!(back.plan.as_deref(), Some("Pro"));
        forget_reading(&dir).unwrap();
        assert!(cursor_limits(&dir).is_none());
        forget_reading(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
