//! The two HTTP sources, as CodexBar calls them (steipete/CodexBar, MIT,
//! `ClaudeOAuthUsageFetcher.swift`, `ClaudeWebAPIFetcher.swift`; ideas only):
//!
//! - OAuth: `GET https://api.anthropic.com/api/oauth/usage` with Claude Code's own
//!   bearer token and the `oauth-2025-04-20` beta header.
//! - Web: `GET https://claude.ai/api/organizations`, then
//!   `/api/organizations/<uuid>/usage`, with the `sessionKey` cookie the user pasted.
//!
//! Both answer the same JSON: `five_hour`, `seven_day`, `seven_day_sonnet`,
//! `seven_day_opus`, each `{utilization, resets_at}` (used percent, ISO-8601), `null`
//! on plans without that window. Two more parts are read, as CodexBar reads them
//! (`ClaudeScopedWeeklyLimitMapper.swift`, `ClaudeRateLimitResetCredits.swift`):
//!
//! - `limits`: a list of entries; one with `group: "weekly"`, `kind: "weekly_scoped"`
//!   is a weekly limit of its own for one model (`scope.model.display_name`, "Fable"),
//!   shown under the weekly window.
//! - `cedar_ember`, sent when the URL asks `?cedar_ember=1`: the free limit resets
//!   ("Reset for free" in Claude's settings), `{eligible, grants: [{resets_left,
//!   starts_at, ends_at, paused, …}]}`. Only counts and dates are read; a grant's id is
//!   a redemption handle and is never touched.
//!
//! Nothing else in the answer is kept.

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use super::http::{Http, Request, Response};
use crate::model::{RateLimits, RateWindow, ResetCredits};

const OAUTH_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage?cedar_ember=1";
const WEB_BASE: &str = "https://claude.ai/api";
const OAUTH_TIMEOUT: Duration = Duration::from_secs(30);
const WEB_TIMEOUT: Duration = Duration::from_secs(15);
const FIVE_HOURS: u64 = 300;
const WEEK: u64 = 7 * 24 * 60;

/// Why a request gave no reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ApiError {
    /// The credential was refused (401/403): sign in again or paste a new cookie.
    Refused(String),
    /// Too many requests; wait this long (seconds) before asking again.
    RateLimited(Option<u64>),
    /// Anything else, as a sentence for the user.
    Other(String),
}

/// Ask the OAuth endpoint. `version` is Claude Code's, for the User-Agent it sends.
pub(crate) fn oauth_usage(
    http: &dyn Http,
    token: &str,
    version: &str,
    now_ms: u64,
) -> Result<RateLimits, ApiError> {
    let request = Request {
        url: OAUTH_USAGE_URL,
        headers: vec![
            ("Authorization", format!("Bearer {token}")),
            ("Accept", "application/json".to_owned()),
            ("Content-Type", "application/json".to_owned()),
            ("anthropic-beta", "oauth-2025-04-20".to_owned()),
            (
                "User-Agent",
                format!("claude-cli/{version} (external, cli)"),
            ),
        ],
        timeout: OAUTH_TIMEOUT,
    };
    let response = http.get(&request).map_err(ApiError::Other)?;
    match response.status {
        200 => parse_usage(&response.body, now_ms),
        401 => Err(ApiError::Refused(
            "Anthropic refused Claude Code's sign-in. Run `claude` in a terminal to sign in again."
                .to_owned(),
        )),
        403 if body_text(&response).contains("user:profile") => Err(ApiError::Refused(
            "Claude Code's sign-in cannot read usage (no user:profile scope). Run `claude` and sign in again."
                .to_owned(),
        )),
        403 => Err(ApiError::Refused(
            "Anthropic refused Claude Code's sign-in (403).".to_owned(),
        )),
        429 => Err(ApiError::RateLimited(response.retry_after_secs)),
        code => Err(ApiError::Other(format!(
            "Anthropic's usage endpoint answered HTTP {code}."
        ))),
    }
}

/// Ask claude.ai with the user's `sessionKey` cookie.
pub(crate) fn web_usage(
    http: &dyn Http,
    session_key: &str,
    now_ms: u64,
) -> Result<RateLimits, ApiError> {
    let cookie = format!("sessionKey={session_key}");
    let get = |url: &str| {
        http.get(&Request {
            url,
            headers: vec![
                ("Cookie", cookie.clone()),
                ("Accept", "application/json".to_owned()),
            ],
            timeout: WEB_TIMEOUT,
        })
        .map_err(ApiError::Other)
    };
    let orgs = get(&format!("{WEB_BASE}/organizations"))?;
    if orgs.status != 200 {
        return Err(web_error(&orgs));
    }
    let org = pick_organization(&orgs.body).ok_or_else(|| {
        ApiError::Other("claude.ai listed no organization for this session.".to_owned())
    })?;
    let usage = get(&format!(
        "{WEB_BASE}/organizations/{org}/usage?cedar_ember=1"
    ))?;
    if usage.status != 200 {
        return Err(web_error(&usage));
    }
    parse_usage(&usage.body, now_ms)
}

fn web_error(response: &Response) -> ApiError {
    let challenge = response.cf_mitigated || body_text(response).contains("Just a moment");
    match response.status {
        403 if challenge => ApiError::Other(
            "claude.ai asked for a browser check (Cloudflare), often on a VPN. Try again later or pick another source."
                .to_owned(),
        ),
        401 | 403 => ApiError::Refused(
            "claude.ai refused the session key. Paste a fresh one in Settings.".to_owned(),
        ),
        429 => ApiError::RateLimited(response.retry_after_secs),
        code => ApiError::Other(format!("claude.ai answered HTTP {code}.")),
    }
}

fn body_text(response: &Response) -> String {
    String::from_utf8_lossy(&response.body[..response.body.len().min(64 * 1024)]).into_owned()
}

/// The organization whose usage to read: one that can chat, else one that is not
/// API-only, else the first. Only a plain UUID is accepted (it goes into a URL).
fn pick_organization(json: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Org {
        uuid: String,
        #[serde(default)]
        capabilities: Vec<String>,
    }
    let orgs: Vec<Org> = serde_json::from_slice(json).ok()?;
    let caps = |o: &Org| -> Vec<String> {
        o.capabilities
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect()
    };
    let chosen = orgs
        .iter()
        .find(|o| caps(o).iter().any(|c| c == "chat"))
        .or_else(|| orgs.iter().find(|o| caps(o) != ["api"]))
        .or_else(|| orgs.first())?;
    let uuid = chosen.uuid.trim();
    let ok =
        (8..=64).contains(&uuid.len()) && uuid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    ok.then(|| uuid.to_ascii_lowercase())
}

/// The windows in a usage answer. A plan without any window (Free, an API key) is an
/// error the user can read, not an empty reading.
pub(crate) fn parse_usage(json: &[u8], now_ms: u64) -> Result<RateLimits, ApiError> {
    let value: Value = serde_json::from_slice(json)
        .map_err(|_| ApiError::Other("The usage answer was not JSON.".to_owned()))?;
    let window = |key: &str, minutes: u64, scope: Option<&str>| -> Option<RateWindow> {
        let w = value.get(key)?;
        let used = w.get("utilization").and_then(Value::as_f64)?;
        if !used.is_finite() {
            return None;
        }
        Some(RateWindow {
            used_percent: used.clamp(0.0, 100.0),
            window_minutes: Some(minutes),
            resets_at_ms: w.get("resets_at").and_then(Value::as_str).and_then(iso_ms),
            scope: scope.map(str::to_owned),
        })
    };
    let weekly =
        window("seven_day", WEEK, None).or_else(|| window("seven_day_oauth_apps", WEEK, None));
    let mut windows: Vec<RateWindow> = [window("five_hour", FIVE_HOURS, None), weekly]
        .into_iter()
        .flatten()
        .collect();
    // A model's own weekly limit sits right under the weekly window; the flat Sonnet
    // and Opus fields follow unless the list already named that model.
    windows.extend(scoped_weekly(&value));
    for w in [
        window("seven_day_sonnet", WEEK, Some("Sonnet")),
        window("seven_day_opus", WEEK, Some("Opus")),
    ]
    .into_iter()
    .flatten()
    {
        if !windows.iter().any(|have| have.scope == w.scope) {
            windows.push(w);
        }
    }
    if windows.is_empty() {
        return Err(ApiError::Other(
            "This account reports no plan limits (a Free plan or an API key).".to_owned(),
        ));
    }
    Ok(RateLimits {
        at_ms: now_ms,
        plan: None,
        windows,
        source: None,
        resets: value
            .get("cedar_ember")
            .and_then(|block| reset_credits(block, now_ms)),
    })
}

/// The longest model name kept as a window's scope.
const SCOPE_MAX: usize = 24;

/// A model name fit to show and store: short, letters, digits, spaces, `.` and `-`.
pub(crate) fn scope_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= SCOPE_MAX
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '-'))
}

/// The per-model weekly limits in the `limits` list, read entry by entry so one odd
/// entry does not hide the others. An entry scoped to every model repeats the weekly
/// window and is skipped; each model counts once.
fn scoped_weekly(value: &Value) -> Vec<RateWindow> {
    let Some(entries) = value.get("limits").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out: Vec<RateWindow> = Vec::new();
    for entry in entries {
        let text = |key: &str| entry.get(key).and_then(Value::as_str);
        if text("group") != Some("weekly") || text("kind") != Some("weekly_scoped") {
            continue;
        }
        let model = entry.get("scope").and_then(|s| s.get("model"));
        let name = model
            .and_then(|m| m.get("display_name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        let id = model
            .and_then(|m| m.get("id"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        let all_models = name.eq_ignore_ascii_case("all models")
            || id == "all-models"
            || id.ends_with("-all-models")
            || id.ends_with("_all_models");
        if all_models || !scope_ok(name) {
            continue;
        }
        let Some(used) = entry
            .get("percent")
            .and_then(Value::as_f64)
            .filter(|p| p.is_finite())
        else {
            continue;
        };
        if out.iter().any(|w| w.scope.as_deref() == Some(name)) {
            continue;
        }
        out.push(RateWindow {
            used_percent: used.clamp(0.0, 100.0),
            window_minutes: Some(WEEK),
            resets_at_ms: text("resets_at").and_then(iso_ms),
            scope: Some(name.to_owned()),
        });
    }
    out
}

/// The most resets one answer may hold; more reads as a malformed answer.
const MAX_RESETS: usize = 50;
/// The most grants looked at.
const MAX_GRANTS: usize = 200;

/// The resets on hand in a `cedar_ember` block at `now_ms`: from grants that are not
/// paused, have resets left, have started, and have not ended. `None` when the account
/// is not eligible, has none, or the block is malformed.
fn reset_credits(block: &Value, now_ms: u64) -> Option<ResetCredits> {
    if block.get("eligible").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let grants = block.get("grants")?.as_array()?;
    if grants.len() > MAX_GRANTS {
        return None;
    }
    let mut expiries: Vec<Option<u64>> = Vec::new();
    for grant in grants {
        // A grant whose pause state is unknown is left out rather than counted.
        let Some(paused) = grant.get("paused").and_then(Value::as_bool) else {
            continue;
        };
        let Some(left) = grant
            .get("resets_left")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
        else {
            continue;
        };
        // An absent or null bound is open; one that cannot be read drops the grant.
        let bound = |key: &str| -> Result<Option<u64>, ()> {
            match grant.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(v) => v.as_str().and_then(iso_ms).map(Some).ok_or(()),
            }
        };
        let (Ok(starts), Ok(ends)) = (bound("starts_at"), bound("ends_at")) else {
            continue;
        };
        let live = !paused
            && left > 0
            && starts.is_none_or(|s| s <= now_ms)
            && ends.is_none_or(|e| e > now_ms);
        if !live {
            continue;
        }
        if expiries.len().saturating_add(left) > MAX_RESETS {
            return None;
        }
        expiries.extend(std::iter::repeat_n(ends, left));
    }
    ResetCredits::from_expiries(&expiries)
}

/// An ISO-8601 time (`2026-11-09T15:00:00.123+00:00`) in Unix milliseconds.
fn iso_ms(text: &str) -> Option<u64> {
    let t = chrono::DateTime::parse_from_rfc3339(text.trim()).ok()?;
    u64::try_from(t.timestamp_millis()).ok()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    type Seen = Vec<(String, Vec<(&'static str, String)>)>;

    /// Canned answers, in order, and the requests seen.
    struct Canned {
        answers: RefCell<Vec<Result<Response, String>>>,
        seen: RefCell<Seen>,
    }

    impl Canned {
        fn new(answers: Vec<Result<Response, String>>) -> Self {
            Self {
                answers: RefCell::new(answers),
                seen: RefCell::new(Vec::new()),
            }
        }
    }

    impl Http for Canned {
        fn get(&self, request: &Request<'_>) -> Result<Response, String> {
            self.seen
                .borrow_mut()
                .push((request.url.to_owned(), request.headers.clone()));
            self.answers.borrow_mut().remove(0)
        }
    }

    #[allow(clippy::unnecessary_wraps)] // reads as one canned answer in the lists below
    fn ok(status: u16, body: &str) -> Result<Response, String> {
        Ok(Response {
            status,
            retry_after_secs: None,
            cf_mitigated: false,
            body: body.as_bytes().to_vec(),
        })
    }

    const USAGE: &str = r#"{
        "five_hour": {"utilization": 13.0, "resets_at": "2026-11-09T15:00:00.000000+00:00"},
        "seven_day": {"utilization": 41.5, "resets_at": "2026-11-12T09:00:00+00:00"},
        "seven_day_sonnet": {"utilization": 120, "resets_at": null},
        "seven_day_opus": null,
        "extra_usage": {"is_enabled": true, "used_credits": 5}
    }"#;

    #[test]
    fn usage_windows_are_read_and_clamped() {
        let r = parse_usage(USAGE.as_bytes(), 7).unwrap();
        assert_eq!(r.at_ms, 7);
        assert_eq!(r.windows.len(), 3);
        assert_eq!(r.windows[0].window_minutes, Some(300));
        assert_eq!(r.windows[0].resets_at_ms, Some(1_794_236_400_000));
        assert!((r.windows[1].used_percent - 41.5).abs() < 1e-9);
        assert_eq!(r.windows[2].scope.as_deref(), Some("Sonnet"));
        assert!((r.windows[2].used_percent - 100.0).abs() < 1e-9);
        assert_eq!(r.windows[2].resets_at_ms, None);
    }

    /// Shaped like the answer CodexBar documents; values made up.
    const WITH_EXTRAS: &str = r#"{
        "five_hour": {"utilization": 3, "resets_at": "2026-11-09T15:00:00+00:00"},
        "seven_day": {"utilization": 13, "resets_at": "2026-11-12T09:00:00+00:00"},
        "seven_day_opus": {"utilization": 9, "resets_at": null},
        "limits": [
            {"kind": "weekly_scoped", "group": "weekly", "percent": 27.5,
             "resets_at": "2026-11-12T09:00:00+00:00",
             "scope": {"model": {"id": "claude-fable", "display_name": "Fable"}}},
            {"kind": "weekly_scoped", "group": "weekly", "percent": 13,
             "scope": {"model": {"id": "weekly-all-models", "display_name": "All models"}}},
            {"kind": "weekly_scoped", "group": "weekly", "percent": 99,
             "scope": {"model": {"id": "x", "display_name": "Fable"}}},
            {"kind": "weekly_scoped", "group": "weekly", "percent": "n/a",
             "scope": {"model": {"display_name": "Opus"}}},
            {"kind": "session", "group": "five_hour", "percent": 3},
            "not an object"
        ],
        "cedar_ember": {"eligible": true, "grants": [
            {"id": "g1", "resets_left": 2, "resets_total": 2, "paused": false,
             "starts_at": "2026-11-01T00:00:00Z", "ends_at": "2027-03-08T00:00:00Z"},
            {"id": "g2", "resets_left": 1, "paused": false, "ends_at": "2026-12-01T00:00:00Z"},
            {"id": "g3", "resets_left": 1, "paused": true, "ends_at": null},
            {"id": "g4", "resets_left": 1, "paused": false, "ends_at": "2026-11-01T00:00:00Z"},
            {"id": "g5", "resets_left": 1, "ends_at": null},
            {"id": "g6", "resets_left": 1, "paused": false, "ends_at": "soon"},
            {"id": "g7", "resets_left": 1, "paused": false, "starts_at": "2027-01-01T00:00:00Z"}
        ]}
    }"#;

    #[test]
    fn a_models_own_weekly_limit_follows_the_weekly_window() {
        let now = iso_ms("2026-11-09T12:00:00Z").unwrap();
        let r = parse_usage(WITH_EXTRAS.as_bytes(), now).unwrap();
        let scopes: Vec<Option<&str>> = r.windows.iter().map(|w| w.scope.as_deref()).collect();
        assert_eq!(scopes, [None, None, Some("Fable"), Some("Opus")]);
        let fable = &r.windows[2];
        assert_eq!(fable.window_minutes, Some(WEEK));
        assert!((fable.used_percent - 27.5).abs() < 1e-9);
        assert_eq!(fable.resets_at_ms, iso_ms("2026-11-12T09:00:00Z"));
        // The flat Opus field still counts when the list has no readable Opus entry.
        assert!((r.windows[3].used_percent - 9.0).abs() < 1e-9);
    }

    #[test]
    fn live_reset_grants_are_counted_with_the_soonest_expiry() {
        let now = iso_ms("2026-11-09T12:00:00Z").unwrap();
        let r = parse_usage(WITH_EXTRAS.as_bytes(), now).unwrap();
        // g1 (two) and g2 count; paused, expired, unknown-pause, unreadable and
        // not-yet-started grants do not.
        let resets = r.resets.unwrap();
        assert_eq!(resets.available, 3);
        assert_eq!(resets.next_expiry_ms, iso_ms("2026-12-01T00:00:00Z"));
        assert_eq!(resets.expiring, 1);
    }

    #[test]
    fn no_resets_unless_eligible_and_sane() {
        let parse = |block: &str| {
            let json = format!(r#"{{"five_hour": {{"utilization": 1}}, "cedar_ember": {block}}}"#);
            parse_usage(json.as_bytes(), 0).unwrap().resets
        };
        assert_eq!(
            parse(r#"{"eligible": false, "grants": [{"resets_left": 1, "paused": false}]}"#),
            None
        );
        assert_eq!(parse(r#"{"eligible": true, "grants": []}"#), None);
        assert_eq!(
            parse(r#"{"eligible": true, "grants": [{"resets_left": 51, "paused": false}]}"#),
            None
        );
        // Huge `resets_left` after a non-empty grant must not overflow `expiries.len() + left`.
        assert_eq!(
            parse(&format!(
                r#"{{"eligible": true, "grants": [{{"resets_left": 1, "paused": false}}, {{"resets_left": {}, "paused": false}}]}}"#,
                u64::MAX
            )),
            None
        );
        assert_eq!(
            parse(&format!(
                r#"{{"eligible": true, "grants": [{{"resets_left": 1, "paused": false}}, {{"resets_left": {}, "paused": false}}]}}"#,
                usize::MAX
            )),
            None
        );
        let open = parse(r#"{"eligible": true, "grants": [{"resets_left": 1, "paused": false}]}"#)
            .unwrap();
        assert_eq!(
            (open.available, open.next_expiry_ms, open.expiring),
            (1, None, 0)
        );
        assert_eq!(parse_usage(USAGE.as_bytes(), 0).unwrap().resets, None);
    }

    #[test]
    fn a_plan_without_windows_says_so() {
        let free = r#"{"five_hour": null, "seven_day": null}"#;
        assert!(
            matches!(parse_usage(free.as_bytes(), 0), Err(ApiError::Other(m)) if m.contains("no plan limits"))
        );
        assert!(parse_usage(b"<html>", 0).is_err());
        let apps = r#"{"seven_day_oauth_apps": {"utilization": 3, "resets_at": null}}"#;
        assert_eq!(
            parse_usage(apps.as_bytes(), 0).unwrap().windows[0].window_minutes,
            Some(WEEK)
        );
    }

    #[test]
    fn oauth_sends_the_beta_header_and_maps_errors() {
        let http = Canned::new(vec![ok(200, USAGE)]);
        let r = oauth_usage(&http, "tok", "2.1.30", 1).unwrap();
        assert_eq!(r.windows.len(), 3);
        let seen = http.seen.borrow();
        assert_eq!(seen[0].0, OAUTH_USAGE_URL);
        assert!(seen[0]
            .1
            .contains(&("Authorization", "Bearer tok".to_owned())));
        assert!(seen[0]
            .1
            .contains(&("anthropic-beta", "oauth-2025-04-20".to_owned())));
        assert!(seen[0]
            .1
            .contains(&("User-Agent", "claude-cli/2.1.30 (external, cli)".to_owned())));

        let http = Canned::new(vec![ok(401, "")]);
        assert!(matches!(
            oauth_usage(&http, "t", "1", 0),
            Err(ApiError::Refused(_))
        ));
        let http = Canned::new(vec![Ok(Response {
            status: 429,
            retry_after_secs: Some(90),
            cf_mitigated: false,
            body: Vec::new(),
        })]);
        assert_eq!(
            oauth_usage(&http, "t", "1", 0),
            Err(ApiError::RateLimited(Some(90)))
        );
        let http = Canned::new(vec![ok(500, "")]);
        assert!(
            matches!(oauth_usage(&http, "t", "1", 0), Err(ApiError::Other(m)) if m.contains("500"))
        );
        let http = Canned::new(vec![Err("Could not resolve host".to_owned())]);
        assert_eq!(
            oauth_usage(&http, "t", "1", 0),
            Err(ApiError::Other("Could not resolve host".to_owned()))
        );
    }

    #[test]
    fn web_picks_the_chat_organization_then_reads_its_usage() {
        let orgs = r#"[
            {"uuid": "11111111-aaaa-bbbb-cccc-000000000001", "capabilities": ["api"]},
            {"uuid": "22222222-aaaa-bbbb-cccc-000000000002", "capabilities": ["chat", "claude_pro"]}
        ]"#;
        let http = Canned::new(vec![ok(200, orgs), ok(200, USAGE)]);
        let r = web_usage(&http, "sk-ant-sid01-abc", 3).unwrap();
        assert_eq!(r.windows.len(), 3);
        let seen = http.seen.borrow();
        assert_eq!(seen[0].0, "https://claude.ai/api/organizations");
        assert_eq!(
            seen[1].0,
            "https://claude.ai/api/organizations/22222222-aaaa-bbbb-cccc-000000000002/usage?cedar_ember=1"
        );
        assert!(seen[1]
            .1
            .contains(&("Cookie", "sessionKey=sk-ant-sid01-abc".to_owned())));
    }

    #[test]
    fn web_errors_name_the_cause() {
        let http = Canned::new(vec![ok(401, "")]);
        assert!(matches!(
            web_usage(&http, "k", 0),
            Err(ApiError::Refused(_))
        ));
        let http = Canned::new(vec![ok(403, "<title>Just a moment...</title>")]);
        assert!(
            matches!(web_usage(&http, "k", 0), Err(ApiError::Other(m)) if m.contains("Cloudflare"))
        );
        let http = Canned::new(vec![ok(200, r#"[{"uuid": "../../evil"}]"#)]);
        assert!(
            matches!(web_usage(&http, "k", 0), Err(ApiError::Other(m)) if m.contains("no organization"))
        );
    }
}
