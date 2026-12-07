//! Pi: `~/.pi/agent/sessions/--<folder>--/<time>_<id>.jsonl`.
//!
//! Checked 2026-11-07 against the pi-coding-agent sources and docs (MIT):
//! `docs/session-format.md`, `session-manager.ts`, `types.ts`.
//!
//! - `<folder>` is the working folder with its leading separator dropped and every
//!   `/`, `\`, and `:` turned into `-`; the session header records the folder itself,
//!   so it is read from there. `PI_CODING_AGENT_DIR` moves `~/.pi/agent` and
//!   `PI_CODING_AGENT_SESSION_DIR` the session folder.
//! - The first line is the header (`type` = `session`, `id`, `timestamp`, `cwd`,
//!   `parentSession`). Every later line has `type`, `id`, `parentId`, and `timestamp`
//!   (RFC 3339): `message` (`message.role` = `user` / `assistant` / `toolResult` / …;
//!   assistant messages carry `model`, `usage`, and `stopReason`), `session_info`
//!   (`name`, the title), `usage` (tokens spent outside the conversation, e.g. cache
//!   warming), `compaction` and `branch_summary` (with the `usage` of writing the
//!   summary). The file is append-only; branches stay in it, so every line counts.
//! - Tokens: `input` (cached input excluded), `cacheRead`, `cacheWrite`, `output`,
//!   and `reasoning` (part of `output`). Costs are ignored: Yardmaster shows no prices.

use std::path::{Path, PathBuf};

use serde_json::Value;
use yardmaster_core::Agent;

use crate::claude::note_skipped;
use crate::fsutil::{files_with_ext, modified_ms, subdirs};
use crate::jsonl::for_each_line;
use crate::live::{file_ends, newest_since, objects_rev, LiveFound, LiveStatus};
use crate::model::{Session, SlotSink, TokenTotals};
use crate::transcript::{clean_prompt, one_line, tool_detail, Entry, Speaker, FIRST_PROMPT_CHARS};
use crate::usage::rfc3339_ms;
use crate::{Error, Result, Scan, Vendor};

/// Reader for Pi's session folder.
#[derive(Debug, Clone)]
pub struct Pi {
    root: PathBuf,
}

impl Pi {
    /// Read the Pi session folder at `root` (normally `~/.pi/agent/sessions`).
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl Vendor for Pi {
    fn agent(&self) -> Agent {
        Agent::Pi
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn sessions(&self) -> Result<Scan> {
        let mut scan = Scan::default();
        if !self.root.is_dir() {
            return Ok(scan);
        }
        let folders = subdirs(&self.root).map_err(|source| Error::Io {
            path: self.root.clone(),
            source,
        })?;
        for folder in folders.iter().filter(|f| is_folder_dir(f)) {
            for path in files_with_ext(folder, "jsonl").unwrap_or_default() {
                match read_session(&path) {
                    Ok(Some(s)) => scan.sessions.push(s),
                    Ok(None) => {}
                    Err(err) => scan
                        .notes
                        .push(format!("Pi: cannot read {}: {err}", path.display())),
                }
            }
        }
        note_skipped(&mut scan, "Pi");
        scan.sort_newest_first();
        Ok(scan)
    }
}

/// `--<folder>--`.
fn is_folder_dir(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.len() > 4 && n.starts_with("--") && n.ends_with("--"))
}

/// Pi's folder name for a working folder.
pub(crate) fn folder_name(cwd: &Path) -> String {
    let text = cwd.to_string_lossy();
    let inner: String = text
        .trim_start_matches(['/', '\\'])
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') {
                '-'
            } else {
                c
            }
        })
        .collect();
    format!("--{inner}--")
}

/// The id at the end of a session file name (`<time>_<id>.jsonl`).
pub(crate) fn id_from_name(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".jsonl")?;
    let (_, id) = stem.rsplit_once('_')?;
    is_safe_id(id).then_some(id)
}

/// An id that can name a file: letters, digits, and `-`, at least eight characters.
pub(crate) fn is_safe_id(id: &str) -> bool {
    id.len() >= 8 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// One session file; `None` when it has no session header.
fn read_session(path: &Path) -> std::io::Result<Option<Session>> {
    let mut acc = Acc::default();
    let skipped = for_each_line(path, |line| acc.line(line))?;
    let Some(id) = acc.id.take().or_else(|| {
        path.file_name()
            .and_then(|n| n.to_str())
            .and_then(id_from_name)
            .map(str::to_owned)
    }) else {
        return Ok(None);
    };
    if !acc.header {
        return Ok(None);
    }
    let mut s = Session::new(Agent::Pi, id, path.to_path_buf());
    s.cwd = acc.cwd.take().map(PathBuf::from);
    s.title = acc.title.take();
    for ts in &acc.times {
        s.saw_timestamp(ts);
    }
    s.turns = acc.turns;
    s.first_prompt = acc.first_prompt.take();
    s.modified_ms = modified_ms(path);
    let fallback = s
        .last_activity_at
        .as_deref()
        .and_then(rfc3339_ms)
        .or(s.modified_ms)
        .unwrap_or(0);
    let mut sink = SlotSink::default();
    for used in &acc.usage {
        s.tokens.add(&used.tokens);
        sink.add(
            used.at.unwrap_or(fallback),
            used.model.as_deref(),
            &used.tokens,
        );
        if let Some(model) = used.model.as_ref().filter(|m| !m.is_empty()) {
            if !s.models.contains(model) {
                s.models.push(model.clone());
            }
        }
    }
    s.models.sort();
    s.usage = sink.into_slots();
    s.bytes = std::fs::metadata(path).map_or(0, |m| m.len());
    s.skipped_lines = skipped;
    Ok(Some(s))
}

#[derive(Debug)]
struct Used {
    at: Option<u64>,
    model: Option<String>,
    tokens: TokenTotals,
}

/// What one pass over a session file collects.
#[derive(Debug, Default)]
struct Acc {
    header: bool,
    id: Option<String>,
    cwd: Option<String>,
    title: Option<String>,
    times: Vec<String>,
    turns: u32,
    first_prompt: Option<String>,
    usage: Vec<Used>,
}

impl Acc {
    /// `false` when the line is not a JSON object.
    fn line(&mut self, bytes: &[u8]) -> bool {
        let Ok(Value::Object(line)) = serde_json::from_slice::<Value>(bytes) else {
            return false;
        };
        let kind = line.get("type").and_then(Value::as_str).unwrap_or("");
        let ts = line.get("timestamp").and_then(Value::as_str);
        if let Some(ts) = ts.filter(|t| !t.is_empty()) {
            // Keep the earliest and latest timestamps seen.
            if self.times.is_empty() {
                self.times.push(ts.to_owned());
            } else if self.times.len() == 1 {
                if ts != self.times[0] {
                    if is_later(ts, &self.times[0]) {
                        self.times.push(ts.to_owned());
                    } else {
                        self.times.insert(0, ts.to_owned());
                    }
                }
            } else {
                if is_later(&self.times[0], ts) {
                    ts.clone_into(&mut self.times[0]);
                }
                if is_later(ts, &self.times[1]) {
                    ts.clone_into(&mut self.times[1]);
                }
            }
        }
        let at = ts.and_then(rfc3339_ms);
        match kind {
            "session" => {
                self.header = true;
                self.id = line.get("id").and_then(Value::as_str).map(str::to_owned);
                self.cwd = line.get("cwd").and_then(Value::as_str).map(str::to_owned);
            }
            "session_info" => {
                if let Some(name) = line
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                {
                    self.title = Some(name.to_owned());
                }
            }
            "message" => {
                let Some(msg) = line.get("message") else {
                    return true;
                };
                match msg.get("role").and_then(Value::as_str) {
                    Some("user") => {
                        if let Some(text) = user_text(msg) {
                            self.turns = self.turns.saturating_add(1);
                            if self.first_prompt.is_none() {
                                self.first_prompt = Some(one_line(&text, FIRST_PROMPT_CHARS));
                            }
                        }
                    }
                    Some("assistant") => {
                        if let Some(tokens) = msg.get("usage").and_then(tokens_of) {
                            let model = msg
                                .get("responseModel")
                                .or_else(|| msg.get("model"))
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            self.usage.push(Used { at, model, tokens });
                        }
                    }
                    _ => {}
                }
            }
            "usage" | "compaction" | "branch_summary" => {
                if let Some(tokens) = line.get("usage").and_then(tokens_of) {
                    let model = line.get("model").and_then(Value::as_str).map(str::to_owned);
                    self.usage.push(Used { at, model, tokens });
                }
            }
            _ => {}
        }
        true
    }
}

/// True when `a` represents a strictly later instant than `b`.
fn is_later(a: &str, b: &str) -> bool {
    match (rfc3339_ms(a), rfc3339_ms(b)) {
        (Some(a), Some(b)) => a > b,
        _ => a > b,
    }
}

/// Pi's `usage` object, normalised.
fn tokens_of(usage: &Value) -> Option<TokenTotals> {
    let n = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
    let t = TokenTotals {
        input: n("input"),
        cache_read: n("cacheRead"),
        cache_write: n("cacheWrite"),
        output: n("output"),
        reasoning: n("reasoning"),
    };
    (t.total() > 0).then_some(t)
}

/// The text of a message's `content`: a string, or the `text` parts of an array.
fn content_text(msg: &Value) -> String {
    match msg.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn user_text(msg: &Value) -> Option<String> {
    clean_prompt(&content_text(msg))
}

/// Append the entries of one session line (for [`crate::transcript`]).
pub(crate) fn parse_line(bytes: &[u8], out: &mut Vec<Entry>) {
    let Ok(line) = serde_json::from_slice::<Value>(bytes) else {
        return;
    };
    if line.get("type").and_then(Value::as_str) != Some("message") {
        return;
    }
    let at = line
        .get("timestamp")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let Some(msg) = line.get("message") else {
        return;
    };
    match msg.get("role").and_then(Value::as_str) {
        Some("user") => {
            if let Some(text) = user_text(msg) {
                out.push(Entry::Message {
                    speaker: Speaker::User,
                    text,
                    at,
                });
            }
        }
        Some("assistant") => {
            let Some(Value::Array(parts)) = msg.get("content") else {
                return;
            };
            for part in parts {
                match part.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let text = part.get("text").and_then(Value::as_str).unwrap_or("");
                        if !text.trim().is_empty() {
                            out.push(Entry::Message {
                                speaker: Speaker::Assistant,
                                text: text.trim().to_owned(),
                                at: at.clone(),
                            });
                        }
                    }
                    Some("toolCall") => {
                        if let Some(name) = part
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|n| !n.is_empty())
                        {
                            out.push(Entry::Tool {
                                name: name.to_owned(),
                                detail: part.get("arguments").and_then(tool_detail),
                                at: at.clone(),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/* --- Live -------------------------------------------------------------------------- */

/// The newest session file of `cwd`'s folder written since `started_ms`.
pub(crate) fn newest_in(root: &Path, cwd: &Path, started_ms: Option<u64>) -> Option<LiveFound> {
    let files = files_with_ext(&root.join(folder_name(cwd)), "jsonl").ok()?;
    let path = newest_since(files, started_ms)?;
    let (head, tail) = file_ends(&path)?;
    let id = objects_rev(&head)
        .last()
        .filter(|v| v.get("type").and_then(Value::as_str) == Some("session"))
        .and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_owned))
        .or_else(|| {
            path.file_name()
                .and_then(|n| n.to_str())
                .and_then(id_from_name)
                .map(str::to_owned)
        })?;
    let (status, since_ms, title) = live_from_tail(&tail);
    Some(LiveFound {
        id,
        title,
        status,
        since_ms,
        transcript: path,
    })
}

/// State from the latest message, title from the latest `session_info`.
fn live_from_tail(tail: &[u8]) -> (LiveStatus, Option<u64>, Option<String>) {
    let mut title = None;
    let mut state = None;
    for v in objects_rev(tail) {
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        if title.is_none() && kind == "session_info" {
            title = v
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned);
        }
        if state.is_none() && kind == "message" {
            let since = v
                .get("timestamp")
                .and_then(Value::as_str)
                .and_then(rfc3339_ms);
            let msg = v.get("message");
            let role = msg.and_then(|m| m.get("role")).and_then(Value::as_str);
            let stop = msg
                .and_then(|m| m.get("stopReason"))
                .and_then(Value::as_str);
            let status = match (role, stop) {
                (Some("assistant"), Some(stop)) if stop != "toolUse" && stop != "pending" => {
                    LiveStatus::Idle
                }
                (Some("assistant" | "user" | "toolResult" | "bashExecution"), _) => {
                    LiveStatus::Working
                }
                _ => continue,
            };
            state = Some((status, since));
        }
        if title.is_some() && state.is_some() {
            break;
        }
    }
    let (status, since) = state.unwrap_or((LiveStatus::Unknown, None));
    (status, since, title)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_and_ids() {
        assert_eq!(folder_name(Path::new("/Users/me/app")), "--Users-me-app--");
        assert_eq!(folder_name(Path::new("C:\\w\\app")), "--C--w-app--");
        assert_eq!(
            id_from_name("2026-11-07T09-00-00-000Z_0199aaaa-bbbb-7ccc-8ddd-eeeeffff0000.jsonl"),
            Some("0199aaaa-bbbb-7ccc-8ddd-eeeeffff0000")
        );
        assert_eq!(id_from_name("x_../../a.jsonl"), None);
    }

    #[test]
    fn lines_collect_tokens_titles_and_prompts() {
        let mut acc = Acc::default();
        for l in [
            r#"{"type":"session","version":3,"id":"0199aaaa-bbbb-7ccc-8ddd-eeeeffff0000","timestamp":"2026-11-07T09:00:00.000Z","cwd":"/w/app"}"#,
            r#"{"type":"message","id":"1","parentId":null,"timestamp":"2026-11-07T09:00:01.000Z","message":{"role":"user","content":"fix the tests","timestamp":1}}"#,
            r#"{"type":"message","id":"2","parentId":"1","timestamp":"2026-11-07T09:00:05.000Z","message":{"role":"assistant","content":[{"type":"thinking","thinking":"…"},{"type":"toolCall","id":"t","name":"bash","arguments":{"command":"cargo test"}}],"provider":"deepseek","model":"deepseek-v4","usage":{"input":100,"output":20,"cacheRead":1000,"cacheWrite":0,"reasoning":5,"totalTokens":1120,"cost":{"total":0.01}},"stopReason":"toolUse"}}"#,
            r#"{"type":"usage","id":"3","parentId":"2","timestamp":"2026-11-07T09:00:06.000Z","kind":"cache_warm","provider":"deepseek","model":"deepseek-v4","usage":{"input":0,"output":0,"cacheRead":50,"cacheWrite":0,"totalTokens":50}}"#,
            r#"{"type":"session_info","id":"4","parentId":"3","timestamp":"2026-11-07T09:00:07.000Z","name":"Fix tests"}"#,
        ] {
            assert!(acc.line(l.as_bytes()));
        }
        assert!(!acc.line(b"not json"));
        assert_eq!(acc.title.as_deref(), Some("Fix tests"));
        assert_eq!(acc.turns, 1);
        assert_eq!(acc.first_prompt.as_deref(), Some("fix the tests"));
        let total: u64 = acc.usage.iter().map(|u| u.tokens.total()).sum();
        assert_eq!(total, 1170);
        assert_eq!(acc.usage[0].model.as_deref(), Some("deepseek-v4"));
        assert_eq!(acc.times.len(), 2);
        // An out-of-order older line must not regress the latest timestamp.
        acc.line(br#"{"type":"usage","timestamp":"2026-11-07T09:00:02.000Z"}"#);
        assert_eq!(acc.times[1], "2026-11-07T09:00:07.000Z");
    }

    #[test]
    fn live_state() {
        let tool = r#"{"type":"message","timestamp":"2026-11-07T09:00:05.000Z","message":{"role":"assistant","content":[],"stopReason":"toolUse"}}"#;
        let done = r#"{"type":"message","timestamp":"2026-11-07T09:00:09.000Z","message":{"role":"assistant","content":[],"stopReason":"stop"}}"#;
        assert_eq!(live_from_tail(tool.as_bytes()).0, LiveStatus::Working);
        let (status, since, _) = live_from_tail(format!("{tool}\n{done}").as_bytes());
        assert_eq!(status, LiveStatus::Idle);
        assert_eq!(since, rfc3339_ms("2026-11-07T09:00:09.000Z"));
    }
}
