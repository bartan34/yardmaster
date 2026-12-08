//! ChatGPT's limit-reset credits for Codex: how many are on hand and when the soonest
//! expires, asked of `chatgpt.com/backend-api/wham/rate-limit-reset-credits` the way
//! CodexBar does it (steipete/CodexBar, MIT; `CodexOAuthUsageFetcher.swift`; ideas
//! only, no code copied). Codex writes its window percentages to its rollouts (see
//! [`crate::quota::codex_limits`]) but not the credits, so they are asked for, and
//! only when the user turns them on in Settings (off by default).
//!
//! Rules (CLAUDE.md, "Codex reset credits"): Codex's own sign-in
//! (`<codex root>/auth.json`, `tokens.access_token` and `tokens.account_id`) is read,
//! held in memory for one request, sent only to chatgpt.com on stdin to `curl`, never
//! logged, never refreshed or written back. Only counts and dates are kept; a credit's
//! id (its redemption handle) is never read. A 429 holds the source for `Retry-After`
//! or five minutes.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::claude_limits::http::{header_ok, Curl, Http, Request};
use crate::model::ResetCredits;

const URL: &str = "https://chatgpt.com/backend-api/wham/rate-limit-reset-credits";
const TIMEOUT: Duration = Duration::from_secs(15);
const RATE_LIMIT_HOLD_MS: u64 = 5 * 60 * 1000;
const RATE_LIMIT_MAX_MS: u64 = 60 * 60 * 1000;
/// The most `auth.json` and a stored reading may weigh.
const MAX_FILE: u64 = 64 * 1024;
/// The most credits counted from one answer.
const MAX_CREDITS: usize = 200;

/// Where the last count is kept: `limits/codex-resets.json` under Yardmaster's data
/// directory.
#[must_use]
pub fn codex_resets_path(data_dir: &Path) -> PathBuf {
    data_dir.join("limits").join("codex-resets.json")
}

/// The stored count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredResets {
    /// When it was read, milliseconds since the Unix epoch.
    pub at_ms: u64,
    /// The credits on hand; `None` when there were none.
    pub resets: Option<ResetCredits>,
}

/// The outcome of [`CodexResetsFetcher::fetch`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodexResetsReport {
    /// The new count (already stored), when the request worked.
    pub reading: Option<StoredResets>,
    /// Why there is none, as a sentence.
    pub error: Option<String>,
}

impl CodexResetsReport {
    fn failed(why: impl Into<String>) -> Self {
        Self {
            reading: None,
            error: Some(why.into()),
        }
    }
}

/// Keeps a 429 hold between fetches; holds no credential.
#[derive(Debug, Default)]
pub struct CodexResetsFetcher {
    hold_until_ms: Option<u64>,
}

impl CodexResetsFetcher {
    /// A fetcher with no hold.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask chatgpt.com with Codex's sign-in under `codex_root`, store the count under
    /// `data_dir`, and say what happened.
    pub fn fetch(&mut self, codex_root: &Path, data_dir: &Path, now_ms: u64) -> CodexResetsReport {
        self.fetch_with(&Curl, codex_root, data_dir, now_ms)
    }

    pub(crate) fn fetch_with(
        &mut self,
        http: &dyn Http,
        codex_root: &Path,
        data_dir: &Path,
        now_ms: u64,
    ) -> CodexResetsReport {
        if let Some(until) = self.hold_until_ms.filter(|u| *u > now_ms) {
            let minutes = (until - now_ms).div_ceil(60_000);
            return CodexResetsReport::failed(format!(
                "chatgpt.com asked to slow down; Yardmaster waits {minutes} more min."
            ));
        }
        let auth = match read_auth(codex_root) {
            Ok(a) => a,
            Err(why) => return CodexResetsReport::failed(why),
        };
        let mut headers = vec![
            ("Authorization", format!("Bearer {}", auth.token)),
            ("Accept", "application/json".to_owned()),
            ("OpenAI-Beta", "codex-1".to_owned()),
            ("originator", "Codex Desktop".to_owned()),
        ];
        if let Some(account) = auth.account {
            headers.push(("ChatGPT-Account-ID", account));
        }
        let response = match http.get(&Request {
            url: URL,
            headers,
            timeout: TIMEOUT,
        }) {
            Ok(r) => r,
            Err(why) => return CodexResetsReport::failed(why),
        };
        match response.status {
            200 => {}
            429 => {
                let hold = response
                    .retry_after_secs
                    .map_or(RATE_LIMIT_HOLD_MS, |s| s.saturating_mul(1000))
                    .clamp(60_000, RATE_LIMIT_MAX_MS);
                self.hold_until_ms = Some(now_ms + hold);
                return CodexResetsReport::failed(format!(
                    "chatgpt.com asked to slow down; Yardmaster waits {} min.",
                    hold.div_ceil(60_000)
                ));
            }
            401 | 403 => {
                return CodexResetsReport::failed(
                    "ChatGPT refused Codex's sign-in. Run `codex` once to renew it.",
                )
            }
            code => return CodexResetsReport::failed(format!("chatgpt.com answered HTTP {code}.")),
        }
        let Ok(resets) = parse_credits(&response.body, now_ms) else {
            return CodexResetsReport::failed(
                "chatgpt.com answered with something other than reset credits.",
            );
        };
        self.hold_until_ms = None;
        let stored = StoredResets {
            at_ms: now_ms,
            resets,
        };
        if let Err(e) = write_stored(&codex_resets_path(data_dir), &stored) {
            return CodexResetsReport::failed(format!("could not store the count ({e})"));
        }
        CodexResetsReport {
            reading: Some(stored),
            error: None,
        }
    }
}

/// Codex's ChatGPT sign-in, for one request.
struct Auth {
    token: String,
    account: Option<String>,
}

/// `tokens.access_token` and `tokens.account_id` from `<codex_root>/auth.json`.
fn read_auth(codex_root: &Path) -> Result<Auth, String> {
    let path = codex_root.join("auth.json");
    let Ok(file) = std::fs::File::open(&path) else {
        return Err(
            "Codex holds no sign-in on this machine. Run `codex` and sign in with ChatGPT."
                .to_owned(),
        );
    };
    let mut buf = Vec::new();
    file.take(MAX_FILE + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Could not read Codex's sign-in ({e})."))?;
    let unreadable = || "Codex's sign-in is not in a form Yardmaster reads.".to_owned();
    if buf.len() as u64 > MAX_FILE {
        return Err(unreadable());
    }
    let v: Value = serde_json::from_slice(&buf).map_err(|_| unreadable())?;
    let tokens = v.get("tokens").filter(|t| t.is_object());
    let Some(tokens) = tokens else {
        return Err(
            "Codex is signed in with an API key; reset credits come with a ChatGPT plan."
                .to_owned(),
        );
    };
    let token = tokens
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|t| t.len() <= 8192 && header_ok(t) && !t.contains(' '))
        .ok_or_else(unreadable)?
        .to_owned();
    let account = tokens
        .get("account_id")
        .and_then(Value::as_str)
        .filter(|a| {
            (1..=128).contains(&a.len())
                && a.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .map(str::to_owned);
    Ok(Auth { token, account })
}

/// An answer that is not this endpoint's (an HTML page, another shape).
#[derive(Debug, PartialEq, Eq)]
struct NotCredits;

/// The credits that can be used now: `status` `available` and not past `expires_at`.
/// `Ok(None)` when there are none.
fn parse_credits(json: &[u8], now_ms: u64) -> Result<Option<ResetCredits>, NotCredits> {
    let v: Value = serde_json::from_slice(json).map_err(|_| NotCredits)?;
    let count = v
        .get("available_count")
        .and_then(Value::as_u64)
        .ok_or(NotCredits)?;
    let credits = v.get("credits").and_then(Value::as_array);
    let expiries: Vec<Option<u64>> = match credits {
        Some(list) if list.len() <= MAX_CREDITS => list
            .iter()
            .filter(|c| c.get("status").and_then(Value::as_str) == Some("available"))
            .filter_map(|c| match c.get("expires_at") {
                None | Some(Value::Null) => Some(None),
                Some(Value::String(t)) => iso_ms(t).filter(|e| *e > now_ms).map(Some),
                // An expiry that cannot be read: the credit is not counted.
                Some(_) => None,
            })
            .collect(),
        Some(_) => return Err(NotCredits),
        // No list: the count alone, with no expiry known.
        None => vec![None; usize::try_from(count.min(MAX_CREDITS as u64)).map_err(|_| NotCredits)?],
    };
    Ok(ResetCredits::from_expiries(&expiries))
}

fn iso_ms(text: &str) -> Option<u64> {
    let t = chrono::DateTime::parse_from_rfc3339(text.trim()).ok()?;
    u64::try_from(t.timestamp_millis()).ok()
}

fn write_stored(path: &Path, stored: &StoredResets) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("no parent directory"))?;
    std::fs::create_dir_all(dir)?;
    let json = serde_json::to_vec(stored).map_err(std::io::Error::other)?;
    let tmp = dir.join(crate::fsutil::unique_tmp_name(
        &dir.join("codex-resets.json"),
    ));
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// The last count under `data_dir`, checked on the way in (at least one credit, no
/// more expiring than on hand, none expired by `now_ms`). `None` when there is none.
#[must_use]
pub fn codex_resets(data_dir: &Path, now_ms: u64) -> Option<ResetCredits> {
    let file = std::fs::File::open(codex_resets_path(data_dir)).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > MAX_FILE {
        return None;
    }
    let stored: StoredResets = serde_json::from_slice(&buf).ok()?;
    stored.resets.filter(|r| {
        r.available > 0 && r.expiring <= r.available && r.next_expiry_ms.is_none_or(|e| e > now_ms)
    })
}

/// Remove the stored count (the user turned reset credits off).
///
/// # Errors
///
/// [`crate::Error::Io`] when the file exists and cannot be removed.
pub fn forget_resets(data_dir: &Path) -> crate::Result<()> {
    let path = codex_resets_path(data_dir);
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(crate::Error::Io { path, source: e })
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::claude_limits::http::Response;

    const NOW: u64 = 1_763_000_000_000; // 2025-11-13T02:13:20Z

    #[derive(Default)]
    struct FakeHttp {
        answers: RefCell<Vec<Response>>,
        seen: RefCell<Vec<Vec<(&'static str, String)>>>,
    }

    impl Http for FakeHttp {
        fn get(&self, request: &Request<'_>) -> Result<Response, String> {
            assert_eq!(request.url, URL);
            self.seen.borrow_mut().push(request.headers.clone());
            let mut answers = self.answers.borrow_mut();
            if answers.is_empty() {
                return Err("offline".to_owned());
            }
            Ok(answers.remove(0))
        }
    }

    fn answer(status: u16, body: &str) -> Response {
        Response {
            status,
            retry_after_secs: None,
            cf_mitigated: false,
            body: body.as_bytes().to_vec(),
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ym-cxr-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Hand-written, not from a real machine.
    const AUTH: &str = r#"{"OPENAI_API_KEY":null,"tokens":{"id_token":"x","access_token":"FAKE.ACCESS.TOKEN","refresh_token":"FAKE-REFRESH","account_id":"acc-123_x"},"last_refresh":"2025-11-01T00:00:00Z"}"#;

    const CREDITS: &str = r#"{"available_count":3,"credits":[
        {"id":"rc_1","reset_type":"weekly","status":"available","granted_at":"2025-11-01T00:00:00Z","expires_at":"2025-11-30T00:00:00Z"},
        {"id":"rc_2","reset_type":"weekly","status":"available","granted_at":"2025-11-02T00:00:00Z","expires_at":"2025-11-20T00:00:00Z"},
        {"id":"rc_3","reset_type":"weekly","status":"available","granted_at":"2025-11-02T00:00:00Z","expires_at":"2025-11-20T00:00:00Z"},
        {"id":"rc_4","reset_type":"weekly","status":"redeemed","granted_at":"2025-10-01T00:00:00Z","expires_at":"2025-12-01T00:00:00Z"},
        {"id":"rc_5","reset_type":"weekly","status":"available","granted_at":"2025-10-01T00:00:00Z","expires_at":"2025-11-01T00:00:00Z"}
    ]}"#;

    #[test]
    fn credits_on_hand_are_counted_with_the_soonest_expiry() {
        let r = parse_credits(CREDITS.as_bytes(), NOW).unwrap().unwrap();
        assert_eq!(r.available, 3);
        assert_eq!(r.next_expiry_ms, iso_ms("2025-11-20T00:00:00Z"));
        assert_eq!(r.expiring, 2);
        assert_eq!(
            parse_credits(br#"{"available_count":0,"credits":[]}"#, NOW),
            Ok(None)
        );
        let r = parse_credits(br#"{"available_count":2}"#, NOW)
            .unwrap()
            .unwrap();
        assert_eq!((r.available, r.next_expiry_ms), (2, None));
        assert_eq!(parse_credits(b"{}", NOW), Err(NotCredits));
        assert_eq!(parse_credits(b"<html>", NOW), Err(NotCredits));
    }

    #[test]
    fn the_sign_in_is_sent_and_only_counts_are_stored() {
        let dir = temp("ok");
        let codex = dir.join("codex");
        std::fs::create_dir_all(&codex).unwrap();
        std::fs::write(codex.join("auth.json"), AUTH).unwrap();
        let data = dir.join("data");
        let http = FakeHttp::default();
        http.answers.borrow_mut().push(answer(200, CREDITS));
        let mut f = CodexResetsFetcher::new();
        let report = f.fetch_with(&http, &codex, &data, NOW);
        assert_eq!(report.error, None);
        let headers = &http.seen.borrow()[0];
        assert!(headers.contains(&("Authorization", "Bearer FAKE.ACCESS.TOKEN".to_owned())));
        assert!(headers.contains(&("ChatGPT-Account-ID", "acc-123_x".to_owned())));
        let stored = std::fs::read_to_string(codex_resets_path(&data)).unwrap();
        assert!(!stored.contains("FAKE") && !stored.contains("rc_"));
        let back = codex_resets(&data, NOW).unwrap();
        assert_eq!(back.available, 3);
        // Once the soonest has expired the count is stale until the next read.
        assert!(codex_resets(&data, back.next_expiry_ms.unwrap()).is_none());
        forget_resets(&data).unwrap();
        assert!(codex_resets(&data, NOW).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_chatgpt_sign_in_sends_nothing() {
        let dir = temp("none");
        let http = FakeHttp::default();
        let mut f = CodexResetsFetcher::new();
        let r = f.fetch_with(&http, &dir, &dir, NOW);
        assert!(r.error.unwrap().contains("no sign-in"));
        std::fs::write(dir.join("auth.json"), r#"{"OPENAI_API_KEY":"sk-FAKE"}"#).unwrap();
        let r = f.fetch_with(&http, &dir, &dir, NOW);
        assert!(r.error.unwrap().contains("API key"));
        std::fs::write(
            dir.join("auth.json"),
            r#"{"tokens":{"access_token":"a\nb","account_id":"x"}}"#,
        )
        .unwrap();
        assert!(f.fetch_with(&http, &dir, &dir, NOW).error.is_some());
        assert!(http.seen.borrow().is_empty(), "{:?}", http.seen.borrow());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refusals_and_429_are_reported_and_held() {
        let dir = temp("refused");
        std::fs::write(dir.join("auth.json"), AUTH).unwrap();
        let http = FakeHttp::default();
        http.answers.borrow_mut().push(answer(401, "{}"));
        http.answers.borrow_mut().push(Response {
            retry_after_secs: Some(120),
            ..answer(429, "")
        });
        let mut f = CodexResetsFetcher::new();
        assert!(f
            .fetch_with(&http, &dir, &dir, NOW)
            .error
            .unwrap()
            .contains("codex"));
        assert!(f
            .fetch_with(&http, &dir, &dir, NOW)
            .error
            .unwrap()
            .contains("2 min"));
        assert!(f
            .fetch_with(&http, &dir, &dir, NOW + 1000)
            .error
            .unwrap()
            .contains("more min"));
        assert_eq!(http.seen.borrow().len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
