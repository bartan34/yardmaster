//! Cursor's token counts, asked of cursor.com. Cursor stopped writing them on disk
//! (its `state.vscdb` bubbles carry `tokenCount` 0/0 since late 2025, checked
//! 2026-12-05), so like every open-source tracker Yardmaster reads the dashboard's
//! usage events: `POST https://cursor.com/api/dashboard/get-filtered-usage-events`
//! with the session cookie [`crate::cursor_limits`] already builds, an
//! `Origin: https://cursor.com` header (Cursor checks it), and a JSON body of
//! `page`, `pageSize`, `startDate`, `endDate` (milliseconds as strings). Request shape
//! and the page-boundary check follow CodexBar's `CursorUsageEventsFetcher.swift`
//! (steipete/CodexBar, MIT; ideas only, no code copied).
//!
//! Only each event's `timestamp`, `model`, and `tokenUsage` (`inputTokens`,
//! `outputTokens`, `cacheReadTokens`, `cacheWriteTokens`) are read; costs, the
//! account, and the team are not. Counts are summed into 15-minute slots per model and
//! kept in `data_dir()/usage/cursor.json` (0600, atomic), Yardmaster's own record:
//! the first fetch covers 30 days, later ones the last two hours before the previous
//! fetch onwards, replacing the slots they cover, so older days stay after Cursor's
//! dashboard forgets them. The events name no folder or conversation, so usage shows
//! them as one "Cursor account" session with no project.
//!
//! Asked only while the user has Cursor limits turned on (Settings → Limits), with
//! the same rules: system `curl`, config on stdin, `https` only, no redirects, a 429
//! hold, at most every 15 minutes in the background.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use yardmaster_core::Agent;

use crate::claude_limits::http::{Http, Request, Response};
use crate::model::{Session, SlotSink, TokenTotals, UsageSlot, USAGE_SLOT_MS};

const EVENTS_URL: &str = "https://cursor.com/api/dashboard/get-filtered-usage-events";
const ORIGIN: &str = "https://cursor.com";
const TIMEOUT: Duration = Duration::from_secs(20);
/// Events per page: small enough that a page stays far below the 1 MiB body cap.
const PAGE_SIZE: usize = 500;
/// The most pages one fetch reads (100 000 events); a longer history is not complete.
const MAX_PAGES: u32 = 200;
/// How far back the first fetch reaches.
const FIRST_SPAN_MS: u64 = 30 * 24 * 60 * 60 * 1000;
/// How far before the previous fetch the next one starts: events can land late.
const OVERLAP_MS: u64 = 2 * 60 * 60 * 1000;
/// Background fetches at most this often; a click always fetches.
pub const USAGE_FLOOR_MS: u64 = 15 * 60 * 1000;
/// The most the stored file may weigh when read back.
const STORED_MAX_BYTES: u64 = 8 * 1024 * 1024;
/// The id of the one session the account's usage is shown as.
pub const ACCOUNT_ID: &str = "cursor.com";
/// That session's title.
const ACCOUNT_TITLE: &str = "Cursor account (cursor.com)";

/// Yardmaster's record of the tokens Cursor's dashboard reported.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CursorUsage {
    /// The end of the newest fetch, milliseconds since the Unix epoch: every slot
    /// before it is complete.
    pub through_ms: u64,
    /// Tokens per 15-minute slot and model, oldest first.
    pub slots: Vec<UsageSlot>,
    /// Which rules the slots were made under (currently 1: model names with spaces and
    /// brackets kept); 0 in records written before the field existed.
    #[serde(default)]
    pub format: u32,
}

/// The current record format. 1: model names with spaces and brackets are kept (format
/// 0 stored such slots with no model). A record below it is fetched again over the
/// whole first span once, so the slots Cursor's dashboard still reports get their
/// model names back; older slots keep theirs empty.
const FORMAT: u32 = 1;

/// Where the record is kept: `usage/cursor.json` under Yardmaster's data directory.
#[must_use]
pub fn cursor_usage_path(data_dir: &Path) -> PathBuf {
    data_dir.join("usage").join("cursor.json")
}

/// The record under `data_dir`, or `None` when there is none or it does not parse.
/// Slots are checked on the way in (aligned starts, a model name of sane length).
#[must_use]
pub fn load(data_dir: &Path) -> Option<CursorUsage> {
    let file = std::fs::File::open(cursor_usage_path(data_dir)).ok()?;
    let mut buf = Vec::new();
    file.take(STORED_MAX_BYTES + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > STORED_MAX_BYTES {
        return None;
    }
    let mut stored: CursorUsage = serde_json::from_slice(&buf).ok()?;
    stored.slots.retain(|s| {
        s.start_ms % USAGE_SLOT_MS == 0
            && s.tokens.total() > 0
            && s.model.as_deref().is_none_or(model_ok)
    });
    Some(stored)
}

fn save(data_dir: &Path, usage: &CursorUsage) -> std::io::Result<()> {
    let path = cursor_usage_path(data_dir);
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("the usage path has no folder"))?;
    std::fs::create_dir_all(dir)?;
    let json = serde_json::to_vec(usage).map_err(std::io::Error::other)?;
    let tmp = crate::fsutil::unique_temp_path(dir, "cursor.json");
    crate::claude_limits::write_private(&tmp, &json)?;
    std::fs::rename(&tmp, &path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// `sessions` with the Cursor account's usage appended as one session (agent Cursor,
/// id [`ACCOUNT_ID`], no folder, no paths) when the record under `data_dir` holds any.
/// For usage only: session lists, History, and Reclaim never see it.
#[must_use]
pub fn with_account(mut sessions: Vec<Session>, data_dir: &Path) -> Vec<Session> {
    if let Some(s) = load(data_dir).and_then(|u| account_session(&u)) {
        sessions.push(s);
    }
    sessions
}

/// [`with_account`] with Yardmaster's own data directory.
#[must_use]
pub fn with_account_here(sessions: Vec<Session>) -> Vec<Session> {
    match yardmaster_core::config::data_dir() {
        Some(dir) => with_account(sessions, &dir),
        None => sessions,
    }
}

fn account_session(usage: &CursorUsage) -> Option<Session> {
    if usage.slots.is_empty() {
        return None;
    }
    let mut s = Session::new(Agent::Cursor, ACCOUNT_ID.to_owned(), PathBuf::new());
    s.paths = Vec::new();
    s.title = Some(ACCOUNT_TITLE.to_owned());
    for slot in &usage.slots {
        s.tokens.add(&slot.tokens);
        if let Some(m) = &slot.model {
            if !s.models.contains(m) {
                s.models.push(m.clone());
            }
        }
    }
    s.models.sort();
    s.usage.clone_from(&usage.slots);
    if let Some(last) = usage.slots.iter().map(|u| u.start_ms).max() {
        s.saw_timestamp(&crate::usage::ms_rfc3339(last));
    }
    Some(s)
}

/// True for the session [`with_account`] adds.
#[must_use]
pub fn is_account(session: &Session) -> bool {
    session.agent == Agent::Cursor && session.id == ACCOUNT_ID && session.paths.is_empty()
}

/// Why a fetch gave nothing new.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FetchError {
    /// cursor.com asked to slow down, for this many seconds when it said.
    RateLimited(Option<u64>),
    /// Anything else, as a message for the user (never a credential).
    Failed(String),
}

/// Fetch the events since the record's last fetch (30 days the first time) up to
/// `now_ms` with `cookie`, fold them into the record under `data_dir`, and save it.
/// The record is left as it was when anything fails.
pub(crate) fn refresh(
    http: &dyn Http,
    cookie: &str,
    data_dir: &Path,
    now_ms: u64,
) -> Result<(), FetchError> {
    let mut usage = load(data_dir).unwrap_or_default();
    let from = if usage.through_ms == 0 || usage.through_ms > now_ms || usage.format < FORMAT {
        now_ms.saturating_sub(FIRST_SPAN_MS)
    } else {
        usage
            .through_ms
            .saturating_sub(OVERLAP_MS)
            .max(now_ms.saturating_sub(FIRST_SPAN_MS))
    };
    // From a slot's start, so the slots replaced below are covered whole.
    let from = from - from % USAGE_SLOT_MS;
    let events = fetch_events(http, cookie, from, now_ms)?;
    let mut sink = SlotSink::default();
    for e in &events {
        sink.add(e.at_ms, e.model.as_deref(), &e.tokens);
    }
    usage.slots.retain(|s| s.start_ms < from);
    usage.slots.extend(sink.into_slots());
    usage.slots.sort_by(|a, b| {
        a.start_ms
            .cmp(&b.start_ms)
            .then_with(|| a.model.cmp(&b.model))
    });
    usage.through_ms = now_ms;
    usage.format = FORMAT;
    save(data_dir, &usage)
        .map_err(|e| FetchError::Failed(format!("could not store Cursor's tokens ({e})")))
}

/// One usage event: when, which model, and its tokens.
#[derive(Debug, Clone, PartialEq)]
struct Event {
    at_ms: u64,
    model: Option<String>,
    tokens: TokenTotals,
}

/// One page of events and the total cursor.com says the query matches.
#[derive(Debug, PartialEq)]
struct Page {
    events: Vec<Event>,
    total: Option<usize>,
    /// Rows on the page, counted before events without tokens were dropped.
    rows: usize,
}

/// Every event between `from_ms` and `to_ms`, page by page until a short page, with
/// rows repeated across a page boundary removed when the reported total proves them.
fn fetch_events(
    http: &dyn Http,
    cookie: &str,
    from_ms: u64,
    to_ms: u64,
) -> Result<Vec<Event>, FetchError> {
    let mut pages: Vec<Vec<Event>> = Vec::new();
    let mut raw_rows = 0usize;
    let mut expected: Option<usize> = None;
    let mut complete = false;
    for page in 1..=MAX_PAGES {
        let body = format!(
            r#"{{"page":{page},"pageSize":{PAGE_SIZE},"startDate":"{from_ms}","endDate":"{to_ms}"}}"#
        );
        let response = http
            .post(
                &Request {
                    url: EVENTS_URL,
                    headers: vec![
                        ("Cookie", format!("WorkosCursorSessionToken={cookie}")),
                        ("Origin", ORIGIN.to_owned()),
                        ("Content-Type", "application/json".to_owned()),
                        ("Accept", "application/json".to_owned()),
                    ],
                    timeout: TIMEOUT,
                },
                &body,
            )
            .map_err(FetchError::Failed)?;
        check_status(&response)?;
        let parsed = parse_page(&response.body).map_err(FetchError::Failed)?;
        if let Some(total) = parsed.total {
            if expected.is_some_and(|e| e != total) {
                return Err(FetchError::Failed(
                    "Cursor's usage changed while it was read; trying again later.".to_owned(),
                ));
            }
            expected = Some(total);
        }
        raw_rows += parsed.rows;
        let short = parsed.rows < PAGE_SIZE;
        if parsed.rows > 0 {
            pages.push(parsed.events);
        }
        if short {
            complete = true;
            break;
        }
    }
    if !complete {
        return Err(FetchError::Failed(
            "Cursor reported more usage than Yardmaster reads at once.".to_owned(),
        ));
    }
    let Some(expected) = expected else {
        return Ok(pages.into_iter().flatten().collect());
    };
    if raw_rows < expected {
        return Err(FetchError::Failed(
            "Cursor's usage came back incomplete; trying again later.".to_owned(),
        ));
    }
    // No event id: drop only as many repeats at page boundaries as the total proves.
    let mut extra = raw_rows - expected;
    let mut out: Vec<Event> = Vec::new();
    let mut previous: Option<&Vec<Event>> = None;
    for page in &pages {
        let skip = previous.map_or(0, |p| boundary_overlap(p, page)).min(extra);
        extra -= skip;
        out.extend(page.iter().skip(skip).cloned());
        previous = Some(page);
    }
    Ok(out)
}

/// How many events at the start of `current` repeat the end of `previous`.
fn boundary_overlap(previous: &[Event], current: &[Event]) -> usize {
    let most = previous.len().min(current.len());
    (1..=most)
        .rev()
        .find(|&k| previous[previous.len() - k..] == current[..k])
        .unwrap_or(0)
}

fn check_status(response: &Response) -> Result<(), FetchError> {
    match response.status {
        200 => Ok(()),
        429 => Err(FetchError::RateLimited(response.retry_after_secs)),
        401 | 403 => Err(FetchError::Failed(
            "cursor.com did not accept the sign-in for its usage events.".to_owned(),
        )),
        status => Err(FetchError::Failed(format!(
            "cursor.com answered {status} for its usage events."
        ))),
    }
}

/// `{"totalUsageEventsCount": n, "usageEventsDisplay": [...]}`. Numbers may come as
/// strings. Events without a timestamp or without tokens are skipped.
fn parse_page(json: &[u8]) -> Result<Page, String> {
    let v: Value = serde_json::from_slice(json)
        .map_err(|_| "cursor.com answered with something other than usage events.".to_owned())?;
    let Some(rows) = v.get("usageEventsDisplay") else {
        // An empty history may leave the list out.
        return match v.get("totalUsageEventsCount").and_then(number) {
            Some(n) => Ok(Page {
                events: Vec::new(),
                total: usize::try_from(n).ok(),
                rows: 0,
            }),
            None => Err("cursor.com's answer held no usage events.".to_owned()),
        };
    };
    let rows = rows
        .as_array()
        .ok_or_else(|| "cursor.com's usage events were not a list.".to_owned())?;
    let events = rows.iter().filter_map(event).collect();
    Ok(Page {
        events,
        total: v
            .get("totalUsageEventsCount")
            .and_then(number)
            .and_then(|n| usize::try_from(n).ok()),
        rows: rows.len(),
    })
}

fn event(row: &Value) -> Option<Event> {
    let at_ms = row.get("timestamp").and_then(number).filter(|t| *t > 0)?;
    let usage = row.get("tokenUsage")?;
    let count = |key: &str| usage.get(key).and_then(number).unwrap_or(0);
    let tokens = TokenTotals {
        input: count("inputTokens"),
        cache_read: count("cacheReadTokens"),
        cache_write: count("cacheWriteTokens"),
        output: count("outputTokens"),
        reasoning: 0,
    };
    if tokens.total() == 0 {
        return None;
    }
    let model = row
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| model_ok(m))
        .map(str::to_owned);
    Some(Event {
        at_ms,
        model,
        tokens,
    })
}

/// A whole non-negative number, as a number or a string of digits.
fn number(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64().or_else(|| {
            n.as_f64()
                .filter(|f| f.is_finite() && *f >= 0.0 && f.fract() == 0.0)
                // A whole, non-negative float below 2^64 here.
                .map(|f| {
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let n = f as u64;
                    n
                })
        }),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// The longest model name kept, in bytes.
const MODEL_MAX: usize = 120;

/// A model name worth keeping: at most [`MODEL_MAX`] bytes of ASCII letters, digits,
/// `.-_:/+`, single inner spaces, and brackets, as Cursor names its routed models
/// (`claude-…-thinking-high (Auto Intelligence)`). Control characters, markup, and
/// anything path-like (a leading `/` or `.`, a `..`) are refused.
fn model_ok(m: &str) -> bool {
    !m.is_empty()
        && m.len() <= MODEL_MAX
        && m.trim() == m
        && !m.contains("  ")
        && !m.starts_with(['/', '.'])
        && !m.contains("..")
        && m.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'.' | b'-' | b'_' | b':' | b'/' | b'+' | b' ' | b'(' | b')' | b'[' | b']'
                )
        })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// 2026-12-05T12:00:00Z.
    const NOW: u64 = 1_796_472_000_000;
    /// How Cursor names a model its Auto mode picked.
    const ROUTED: &str = "claude-haiku-5-5-thinking-high (Auto Intelligence)";

    /// A POST as sent: URL, headers, body.
    type Sent = (String, Vec<(&'static str, String)>, String);

    #[derive(Default)]
    struct FakeHttp {
        posts: RefCell<Vec<Response>>,
        seen: RefCell<Vec<Sent>>,
    }

    impl Http for FakeHttp {
        fn get(&self, _request: &Request<'_>) -> Result<Response, String> {
            Err("no GET here".to_owned())
        }

        fn post(&self, request: &Request<'_>, body: &str) -> Result<Response, String> {
            self.seen.borrow_mut().push((
                request.url.to_owned(),
                request.headers.clone(),
                body.to_owned(),
            ));
            let mut posts = self.posts.borrow_mut();
            if posts.is_empty() {
                return Err("offline".to_owned());
            }
            Ok(posts.remove(0))
        }
    }

    fn ok(body: String) -> Response {
        Response {
            status: 200,
            retry_after_secs: None,
            cf_mitigated: false,
            body: body.into_bytes(),
        }
    }

    fn row(at: u64, model: &str, input: u64, output: u64) -> String {
        format!(
            r#"{{"timestamp":"{at}","model":"{model}","kind":"USAGE_EVENT_KIND_INCLUDED_IN_PLAN","tokenUsage":{{"inputTokens":{input},"outputTokens":{output},"cacheReadTokens":100,"cacheWriteTokens":0,"totalCents":1.5}},"chargedCents":3,"owningUser":"1"}}"#
        )
    }

    fn page(total: usize, rows: &[String]) -> String {
        format!(
            r#"{{"totalUsageEventsCount":{total},"usageEventsDisplay":[{}]}}"#,
            rows.join(",")
        )
    }

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ym-cursor-usage-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn events_become_slots_per_model_and_only_tokens_are_kept() {
        let p = parse_page(
            page(
                3,
                &[
                    row(NOW - 1000, "claude-4.5-sonnet-thinking", 10, 2),
                    row(NOW - 2000, "auto", 5, 1),
                    // No tokens: not an event worth keeping, still a row on the page.
                    r#"{"timestamp":"1","model":"x","tokenUsage":{}}"#.to_owned(),
                ],
            )
            .as_bytes(),
        )
        .unwrap();
        assert_eq!(p.rows, 3);
        assert_eq!(p.total, Some(3));
        assert_eq!(p.events.len(), 2);
        assert_eq!(p.events[0].tokens.input, 10);
        assert_eq!(p.events[0].tokens.cache_read, 100);
        assert_eq!(
            p.events[0].model.as_deref(),
            Some("claude-4.5-sonnet-thinking")
        );
        assert!(parse_page(b"<html>").is_err());
        assert!(parse_page(b"{}").is_err());
        let empty = parse_page(br#"{"totalUsageEventsCount":"0"}"#).unwrap();
        assert_eq!((empty.rows, empty.total), (0, Some(0)));
    }

    #[test]
    fn a_fetch_pages_until_a_short_page_and_stores_the_slots() {
        let dir = temp("fetch");
        let http = FakeHttp::default();
        let full: Vec<String> = (0..PAGE_SIZE as u64)
            .map(|i| row(NOW - 10_000 - i, "gpt-5", 1, 1))
            .collect();
        http.posts.borrow_mut().extend([
            ok(page(PAGE_SIZE + 1, &full)),
            ok(page(PAGE_SIZE + 1, &[row(NOW - 50_000, "auto", 7, 3)])),
        ]);
        refresh(&http, "user_1%3A%3Atok", &dir, NOW).unwrap();
        let seen = http.seen.borrow();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].0, EVENTS_URL);
        assert!(seen[0].1.iter().any(|(k, v)| *k == "Origin" && v == ORIGIN));
        assert!(seen[0]
            .1
            .iter()
            .any(|(k, v)| *k == "Cookie" && v == "WorkosCursorSessionToken=user_1%3A%3Atok"));
        assert!(seen[0].2.contains(r#""page":1"#));
        assert!(seen[1].2.contains(r#""page":2"#));
        let from = NOW - FIRST_SPAN_MS;
        let from = from - from % USAGE_SLOT_MS;
        assert!(seen[0].2.contains(&format!(r#""startDate":"{from}""#)));
        assert!(seen[0].2.contains(&format!(r#""endDate":"{NOW}""#)));
        drop(seen);
        let stored = load(&dir).unwrap();
        assert_eq!(stored.through_ms, NOW);
        let total: u64 = stored.slots.iter().map(|s| s.tokens.total()).sum();
        assert_eq!(total, PAGE_SIZE as u64 * 102 + 110);
        // The account session carries it, with no folder and no paths.
        let sessions = with_account(Vec::new(), &dir);
        assert_eq!(sessions.len(), 1);
        assert!(is_account(&sessions[0]));
        assert_eq!(sessions[0].tokens.total(), total);
        assert_eq!(
            sessions[0].models,
            vec!["auto".to_owned(), "gpt-5".to_owned()]
        );
        assert_eq!(sessions[0].cwd, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_later_fetch_replaces_only_the_slots_it_covers() {
        let dir = temp("later");
        let old_slot = NOW - 3 * 24 * 60 * 60 * 1000;
        let old_slot = old_slot - old_slot % USAGE_SLOT_MS;
        let recent = NOW - 30 * 60 * 1000;
        let recent = recent - recent % USAGE_SLOT_MS;
        let slot = |start_ms, n| UsageSlot {
            start_ms,
            model: Some("gpt-5".to_owned()),
            tokens: TokenTotals {
                input: n,
                ..TokenTotals::default()
            },
        };
        save(
            &dir,
            &CursorUsage {
                through_ms: NOW - 60 * 60 * 1000,
                slots: vec![slot(old_slot, 40), slot(recent, 5)],
                format: FORMAT,
            },
        )
        .unwrap();
        let http = FakeHttp::default();
        http.posts
            .borrow_mut()
            .push(ok(page(1, &[row(recent + 1000, "gpt-5", 8, 0)])));
        refresh(&http, "c", &dir, NOW).unwrap();
        let from = NOW - 60 * 60 * 1000 - OVERLAP_MS;
        let from = from - from % USAGE_SLOT_MS;
        assert!(http.seen.borrow()[0]
            .2
            .contains(&format!(r#""startDate":"{from}""#)));
        let stored = load(&dir).unwrap();
        assert_eq!(stored.slots.len(), 2);
        assert_eq!(stored.slots[0].tokens.input, 40, "an older slot stays");
        assert_eq!(
            stored.slots[1].tokens.input, 8,
            "a covered slot is replaced, not added to"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn failures_leave_the_record_alone() {
        let dir = temp("fail");
        let http = FakeHttp::default();
        http.posts.borrow_mut().push(Response {
            status: 429,
            retry_after_secs: Some(120),
            cf_mitigated: false,
            body: Vec::new(),
        });
        assert_eq!(
            refresh(&http, "c", &dir, NOW),
            Err(FetchError::RateLimited(Some(120)))
        );
        assert!(load(&dir).is_none());
        // A total that changes between pages is not trusted.
        let full: Vec<String> = (0..PAGE_SIZE as u64)
            .map(|i| row(NOW - i - 1, "m", 1, 0))
            .collect();
        http.posts
            .borrow_mut()
            .extend([ok(page(PAGE_SIZE + 1, &full)), ok(page(PAGE_SIZE + 2, &[]))]);
        assert!(matches!(
            refresh(&http, "c", &dir, NOW),
            Err(FetchError::Failed(_))
        ));
        // Fewer rows than the total: incomplete.
        http.posts
            .borrow_mut()
            .push(ok(page(5, &[row(NOW - 1, "m", 1, 0)])));
        assert!(matches!(
            refresh(&http, "c", &dir, NOW),
            Err(FetchError::Failed(_))
        ));
        assert!(load(&dir).is_none());
        assert!(with_account(Vec::new(), &dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rows_repeated_at_a_page_boundary_count_once_when_the_total_says_so() {
        let dir = temp("overlap");
        let http = FakeHttp::default();
        let mut first: Vec<String> = (0..PAGE_SIZE as u64)
            .map(|i| row(NOW - 100_000 + i, "m", 1, 0))
            .collect();
        first.reverse();
        let repeated = first[PAGE_SIZE - 1].clone();
        // The last row of page 1 comes again at the top of page 2; the total is one less.
        http.posts.borrow_mut().extend([
            ok(page(PAGE_SIZE + 1, &first)),
            ok(page(
                PAGE_SIZE + 1,
                &[repeated, row(NOW - 200_000, "m", 1, 0)],
            )),
        ]);
        refresh(&http, "c", &dir, NOW).unwrap();
        let input: u64 = load(&dir)
            .unwrap()
            .slots
            .iter()
            .map(|s| s.tokens.input)
            .sum();
        assert_eq!(input, PAGE_SIZE as u64 + 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_stored_record_is_checked_on_the_way_in() {
        let dir = temp("stored");
        let bad = CursorUsage {
            through_ms: NOW,
            slots: vec![
                UsageSlot {
                    start_ms: 7,
                    model: None,
                    tokens: TokenTotals {
                        input: 1,
                        ..TokenTotals::default()
                    },
                },
                UsageSlot {
                    start_ms: USAGE_SLOT_MS,
                    model: Some("<script>".to_owned()),
                    tokens: TokenTotals {
                        input: 1,
                        ..TokenTotals::default()
                    },
                },
            ],
            format: FORMAT,
        };
        save(&dir, &bad).unwrap();
        assert!(load(&dir).unwrap().slots.is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(cursor_usage_path(&dir))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn routed_model_names_are_kept_and_path_like_ones_refused() {
        for good in [
            ROUTED,
            "gpt-5.1-codex",
            "openrouter/some-model:free",
            "composer-1 [fast]",
        ] {
            assert!(model_ok(good), "{good}");
        }
        let long = "m".repeat(MODEL_MAX + 1);
        for bad in [
            "",
            " padded",
            "two  spaces",
            "<script>",
            "line\nbreak",
            "tab\there",
            "/etc/passwd",
            "../up",
            "a/../b",
            ".hidden",
            "C:\\path",
            "naïve",
            long.as_str(),
        ] {
            assert!(!model_ok(bad), "{bad:?}");
        }
        let page = page(1, &[row(NOW - 60_000, ROUTED, 5, 1)]);
        let parsed = parse_page(page.as_bytes()).unwrap();
        assert_eq!(parsed.events[0].model.as_deref(), Some(ROUTED));
    }

    /// A record from before the format field kept routed models' slots with no name;
    /// the next fetch reads the whole first span again and replaces them.
    #[test]
    fn an_old_record_is_fetched_again_over_the_first_span_once() {
        let dir = temp("format");
        let recent = NOW - 3 * 60 * 60 * 1000;
        let recent = recent - recent % USAGE_SLOT_MS;
        let unnamed = UsageSlot {
            start_ms: recent,
            model: None,
            tokens: TokenTotals {
                input: 9,
                ..TokenTotals::default()
            },
        };
        // Written as format 0 did: no `format` key at all.
        let old = serde_json::json!({ "through_ms": NOW - 60 * 60 * 1000, "slots": [unnamed] });
        let path = cursor_usage_path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, old.to_string()).unwrap();
        assert_eq!(load(&dir).unwrap().format, 0);

        let http = FakeHttp::default();
        http.posts
            .borrow_mut()
            .push(ok(page(1, &[row(recent + 1000, ROUTED, 9, 0)])));
        refresh(&http, "c", &dir, NOW).unwrap();
        let from = NOW - FIRST_SPAN_MS;
        let from = from - from % USAGE_SLOT_MS;
        assert!(http.seen.borrow()[0]
            .2
            .contains(&format!(r#""startDate":"{from}""#)));
        let stored = load(&dir).unwrap();
        assert_eq!(stored.format, FORMAT);
        assert_eq!(stored.slots.len(), 1);
        assert_eq!(stored.slots[0].model.as_deref(), Some(ROUTED));

        // The next fetch is incremental again.
        http.posts.borrow_mut().push(ok(page(0, &[])));
        refresh(&http, "c", &dir, NOW + 60_000).unwrap();
        let from = NOW - OVERLAP_MS;
        let from = from - from % USAGE_SLOT_MS;
        assert!(http.seen.borrow()[1]
            .2
            .contains(&format!(r#""startDate":"{from}""#)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
