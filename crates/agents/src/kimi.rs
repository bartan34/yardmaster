//! Kimi Code: `~/.kimi-code/sessions/<workspace>/<session id>/`.
//!
//! Checked 2026-11-07 against the Kimi Code docs (`data-locations.md`) and the
//! generated manifests in its sources (`wire-manifest.d.ts`, protocol 1.5, and
//! `state-manifest.d.ts`).
//!
//! - `<workspace>` is `wd_<slug>_<12 hex>` for a working folder or `wm_<uuid>` for a
//!   managed project. `KIMI_CODE_HOME` moves `~/.kimi-code`. A top-level
//!   `session_index.jsonl` lists `sessionId`, `sessionDir`, and `workDir`.
//! - A session folder holds `state.json` (`id`, `title`, `lastPrompt`, `createdAt` and
//!   `updatedAt` in ms, `archived`, `cwd`), `agents/main/wire.jsonl` (the main
//!   agent's record), `agents/agent-<n>/wire.jsonl` (subagents), and plans, tasks,
//!   logs, and cron state.
//! - `wire.jsonl` opens with a `metadata` line; every record is `{"type", …payload,
//!   "time"}`. Read here: `turn.prompt` (`input` parts; `origin` = `user` is a typed
//!   prompt), `context.append_message` (`message` with `role`, `content` parts
//!   `text` / `think`, `toolCalls`, and on assistant replies `usage`), `llm.request`
//!   (`model`), `turn.ended`, and `interaction.request` / `interaction.resolved`.
//! - Tokens come from each reply's `message.usage` in every agent's own wire:
//!   `inputOther` (cached input excluded), `inputCacheRead`, `inputCacheCreation`,
//!   `output`. A wire without any is read from its `usage.record` lines instead
//!   (those are summaries; counting both would count twice). `subagent.completed`
//!   repeats a subagent's own total and is skipped.
//!
//! The transcript sits inside a folder Kimi Code indexes, so Reclaim does not move
//! Kimi Code sessions.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;
use yardmaster_core::Agent;

use crate::claude::note_skipped;
use crate::fsutil::{modified_ms, subdirs, tree_bytes};
use crate::jsonl::for_each_line;
use crate::live::{file_ends, newest_since, objects_rev, LiveFound, LiveStatus};
use crate::model::{Session, SlotSink, TokenTotals};
use crate::transcript::{clean_prompt, one_line, tool_detail, Entry, Speaker, FIRST_PROMPT_CHARS};
use crate::usage::{ms_rfc3339, rfc3339_ms};
use crate::{Error, Result, Scan, Vendor};

/// Largest `state.json` read.
const STATE_MAX_BYTES: u64 = 1024 * 1024;

/// Reader for Kimi Code's data folder.
#[derive(Debug, Clone)]
pub struct KimiCode {
    root: PathBuf,
}

impl KimiCode {
    /// Read the Kimi Code folder at `root` (normally `~/.kimi-code`).
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl Vendor for KimiCode {
    fn agent(&self) -> Agent {
        Agent::KimiCode
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn sessions(&self) -> Result<Scan> {
        let mut scan = Scan::default();
        let sessions = self.root.join("sessions");
        if !sessions.is_dir() {
            return Ok(scan);
        }
        let workspaces = subdirs(&sessions).map_err(|source| Error::Io {
            path: sessions.clone(),
            source,
        })?;
        let index = read_index(&self.root);
        for workspace in workspaces.iter().filter(|w| is_workspace_dir(w)) {
            for dir in subdirs(workspace).unwrap_or_default() {
                match read_session(&dir, &index) {
                    Ok(Some(s)) => scan.sessions.push(s),
                    Ok(None) => {}
                    Err(err) => scan
                        .notes
                        .push(format!("Kimi Code: cannot read {}: {err}", dir.display())),
                }
            }
        }
        note_skipped(&mut scan, "Kimi Code");
        scan.sort_newest_first();
        Ok(scan)
    }
}

fn is_workspace_dir(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("wd_") || n.starts_with("wm_"))
}

/// An id that can name a folder: letters, digits, `-`, and `_`.
fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// One line of `session_index.jsonl`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexLine {
    session_id: String,
    #[serde(default)]
    session_dir: Option<String>,
    #[serde(default)]
    work_dir: Option<String>,
}

fn read_index(root: &Path) -> HashMap<String, IndexLine> {
    let mut out = HashMap::new();
    let _ = for_each_line(
        &root.join("session_index.jsonl"),
        |line| match serde_json::from_slice::<IndexLine>(line) {
            Ok(l) => {
                out.insert(l.session_id.clone(), l);
                true
            }
            Err(_) => false,
        },
    );
    out
}

/// The fields of `state.json` this module reads.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    last_prompt: Option<String>,
    #[serde(default)]
    created_at: Option<f64>,
    #[serde(default)]
    updated_at: Option<f64>,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    cwd: Option<String>,
}

fn read_state(dir: &Path) -> Option<State> {
    let path = dir.join("state.json");
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > STATE_MAX_BYTES {
        return None;
    }
    serde_json::from_slice(&fs::read(&path).ok()?).ok()
}

/// The wires of a session, main agent first.
fn wires(dir: &Path) -> Vec<PathBuf> {
    let agents = dir.join("agents");
    let main = agents.join("main").join("wire.jsonl");
    let mut out = Vec::new();
    if main.is_file() {
        out.push(main);
    }
    for sub in subdirs(&agents).unwrap_or_default() {
        if sub.file_name().is_some_and(|n| n == "main") {
            continue;
        }
        let wire = sub.join("wire.jsonl");
        if wire.is_file() {
            out.push(wire);
        }
    }
    out
}

fn read_session(
    dir: &Path,
    index: &HashMap<String, IndexLine>,
) -> std::io::Result<Option<Session>> {
    let wires = wires(dir);
    let Some(main) = wires.first().cloned() else {
        return Ok(None);
    };
    let state = read_state(dir).unwrap_or_default();
    let Some(id) = state
        .id
        .clone()
        .or_else(|| dir.file_name().and_then(|n| n.to_str()).map(str::to_owned))
        .filter(|id| is_safe_id(id))
    else {
        return Ok(None);
    };
    let mut s = Session::new(Agent::KimiCode, id.clone(), main.clone());
    let mut sink = SlotSink::default();
    let mut skipped = 0;
    let mut cwd = None;
    for (n, wire) in wires.iter().enumerate() {
        let mut acc = Acc::default();
        skipped += for_each_line(wire, |line| acc.line(line))?;
        let fallback = acc.last_ms.or(modified_ms(wire)).unwrap_or(0);
        for (at, model, tokens) in acc.used() {
            s.tokens.add(&tokens);
            sink.add(at.unwrap_or(fallback), model.as_deref(), &tokens);
            if let Some(model) = model.filter(|m| !m.is_empty()) {
                if !s.models.contains(&model) {
                    s.models.push(model);
                }
            }
        }
        if n == 0 {
            s.turns = acc.turns;
            s.first_prompt = acc.first_prompt.take();
            cwd = acc.cwd.take();
            for ms in [acc.first_ms, acc.last_ms].into_iter().flatten() {
                s.saw_timestamp(&ms_rfc3339(ms));
            }
        } else {
            s.subagents = s.subagents.saturating_add(1);
            s.paths.push(wire.clone());
        }
    }
    for ms in [state.created_at, state.updated_at].into_iter().flatten() {
        if let Some(ms) = ms_from_number(ms) {
            s.saw_timestamp(&ms_rfc3339(ms));
        }
    }
    s.models.sort();
    s.usage = sink.into_slots();
    s.title = state
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned);
    if s.first_prompt.is_none() {
        s.first_prompt = state
            .last_prompt
            .as_deref()
            .and_then(clean_prompt)
            .map(|p| one_line(&p, FIRST_PROMPT_CHARS));
    }
    s.archived = state.archived;
    s.cwd = state
        .cwd
        .filter(|c| !c.is_empty())
        .or_else(|| index.get(&id).and_then(|l| l.work_dir.clone()))
        .or(cwd)
        .map(PathBuf::from);
    s.modified_ms = wires.iter().filter_map(|w| modified_ms(w)).max();
    s.bytes = tree_bytes(dir);
    s.skipped_lines = skipped;
    Ok(Some(s))
}

/// A wire `time` (ms or seconds since the epoch, or RFC 3339) in ms.
fn time_ms(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_f64().and_then(ms_from_number),
        Value::String(s) => rfc3339_ms(s),
        _ => None,
    }
}

/// Seconds or ms since the epoch, in ms.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // range-checked first
fn ms_from_number(n: f64) -> Option<u64> {
    if !n.is_finite() || n <= 0.0 || n > 1e15 {
        return None;
    }
    // Before 2001-09-09 in ms means the number is seconds.
    let ms = if n < 1e12 { n * 1000.0 } else { n };
    Some(ms as u64)
}

/// What one pass over a wire collects.
#[derive(Debug, Default)]
struct Acc {
    turns: u32,
    first_prompt: Option<String>,
    cwd: Option<String>,
    first_ms: Option<u64>,
    last_ms: Option<u64>,
    model: Option<String>,
    replies: Vec<(Option<u64>, Option<String>, TokenTotals)>,
    records: Vec<(Option<u64>, Option<String>, TokenTotals)>,
}

impl Acc {
    fn line(&mut self, bytes: &[u8]) -> bool {
        let Ok(Value::Object(r)) = serde_json::from_slice::<Value>(bytes) else {
            return false;
        };
        let at = r.get("time").and_then(time_ms);
        if let Some(ms) = at {
            self.first_ms = Some(self.first_ms.map_or(ms, |cur| cur.min(ms)));
            self.last_ms = Some(self.last_ms.map_or(ms, |cur| cur.max(ms)));
        }
        match r.get("type").and_then(Value::as_str).unwrap_or("") {
            "turn.prompt" => {
                if let Some(text) = prompt_text(&r) {
                    self.turns = self.turns.saturating_add(1);
                    if self.first_prompt.is_none() {
                        self.first_prompt = Some(one_line(&text, FIRST_PROMPT_CHARS));
                    }
                }
            }
            "llm.request" => {
                if let Some(m) = r.get("model").and_then(Value::as_str) {
                    self.model = Some(m.to_owned());
                }
            }
            "config.update" => {
                if let Some(c) = r
                    .get("environmentDisclosure")
                    .and_then(|e| e.get("cwd"))
                    .and_then(Value::as_str)
                {
                    self.cwd = Some(c.to_owned());
                }
            }
            "context.append_message" => {
                let Some(msg) = r.get("message") else {
                    return true;
                };
                let reply = msg.get("role").and_then(Value::as_str) == Some("assistant")
                    && msg.get("partial").and_then(Value::as_bool) != Some(true);
                if reply {
                    if let Some(t) = msg.get("usage").and_then(tokens_of) {
                        self.replies.push((at, self.model.clone(), t));
                    }
                }
            }
            "usage.record" if r.get("usageScope").and_then(Value::as_str) != Some("session") => {
                if let Some(t) = r.get("usage").and_then(tokens_of) {
                    let model = r.get("model").and_then(Value::as_str).map(str::to_owned);
                    self.records.push((at, model, t));
                }
            }
            _ => {}
        }
        true
    }

    /// Reply usage when the wire has any, else its usage records.
    fn used(&mut self) -> Vec<(Option<u64>, Option<String>, TokenTotals)> {
        if self.replies.is_empty() {
            std::mem::take(&mut self.records)
        } else {
            std::mem::take(&mut self.replies)
        }
    }
}

/// Kimi's `TokenUsage`, normalised.
fn tokens_of(u: &Value) -> Option<TokenTotals> {
    let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
    let t = TokenTotals {
        input: n("inputOther"),
        cache_read: n("inputCacheRead"),
        cache_write: n("inputCacheCreation"),
        output: n("output"),
        reasoning: 0,
    };
    (t.total() > 0).then_some(t)
}

/// The `text` parts of a content array.
fn parts_text(parts: Option<&Value>) -> String {
    parts
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// The text of a typed prompt (`turn.prompt` with `origin` = `user`).
fn prompt_text(r: &serde_json::Map<String, Value>) -> Option<String> {
    if r.get("origin").and_then(Value::as_str) != Some("user") {
        return None;
    }
    clean_prompt(&parts_text(r.get("input")))
}

/// Append the entries of one wire line (for [`crate::transcript`]).
pub(crate) fn parse_line(bytes: &[u8], out: &mut Vec<Entry>) {
    let Ok(Value::Object(r)) = serde_json::from_slice::<Value>(bytes) else {
        return;
    };
    let at = r.get("time").and_then(time_ms).map(ms_rfc3339);
    match r.get("type").and_then(Value::as_str).unwrap_or("") {
        "turn.prompt" => {
            if let Some(text) = prompt_text(&r) {
                out.push(Entry::Message {
                    speaker: Speaker::User,
                    text,
                    at,
                });
            }
        }
        "context.append_message" => {
            let Some(msg) = r.get("message") else {
                return;
            };
            if msg.get("role").and_then(Value::as_str) != Some("assistant")
                || msg.get("partial").and_then(Value::as_bool) == Some(true)
            {
                return;
            }
            let text = parts_text(msg.get("content"));
            if !text.trim().is_empty() {
                out.push(Entry::Message {
                    speaker: Speaker::Assistant,
                    text: text.trim().to_owned(),
                    at: at.clone(),
                });
            }
            for call in msg
                .get("toolCalls")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(name) = call
                    .get("name")
                    .or_else(|| call.get("function").and_then(|f| f.get("name")))
                    .and_then(Value::as_str)
                    .filter(|n| !n.is_empty())
                else {
                    continue;
                };
                let args = call
                    .get("arguments")
                    .or_else(|| call.get("function").and_then(|f| f.get("arguments")));
                let args = match args {
                    Some(Value::String(s)) => serde_json::from_str::<Value>(s).ok(),
                    Some(v @ Value::Object(_)) => Some(v.clone()),
                    _ => None,
                };
                out.push(Entry::Tool {
                    name: name.to_owned(),
                    detail: args.as_ref().and_then(tool_detail),
                    at: at.clone(),
                });
            }
        }
        _ => {}
    }
}

/* --- Live -------------------------------------------------------------------------- */

/// The newest session of `cwd` (from `session_index.jsonl`) whose main wire was
/// written since `started_ms`.
pub(crate) fn newest_in(root: &Path, cwd: &Path, started_ms: Option<u64>) -> Option<LiveFound> {
    let sessions = root.join("sessions");
    let wires: Vec<(PathBuf, String)> = read_index(root)
        .into_values()
        .filter(|l| is_safe_id(&l.session_id))
        .filter(|l| {
            l.work_dir
                .as_deref()
                .is_some_and(|w| same_folder(Path::new(w), cwd))
        })
        .filter_map(|l| {
            let dir = PathBuf::from(l.session_dir?);
            let dir = if dir.is_absolute() {
                dir
            } else {
                root.join(dir)
            };
            // Only folders inside the session tree.
            dir.starts_with(&sessions).then(|| {
                (
                    dir.join("agents").join("main").join("wire.jsonl"),
                    l.session_id,
                )
            })
        })
        .collect();
    let path = newest_since(wires.iter().map(|(p, _)| p.clone()), started_ms)?;
    let id = wires.into_iter().find(|(p, _)| *p == path)?.1;
    let (_, tail) = file_ends(&path)?;
    let (status, since_ms) = live_from_tail(&tail);
    let title = path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .and_then(read_state)
        .and_then(|s| s.title)
        .filter(|t| !t.trim().is_empty());
    Some(LiveFound {
        id,
        title,
        status,
        since_ms,
        transcript: path,
    })
}

fn same_folder(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// State from the wire's tail: a question or approval nobody answered yet waits, a
/// prompt works, an ended turn idles.
fn live_from_tail(tail: &[u8]) -> (LiveStatus, Option<u64>) {
    let mut resolved: Vec<String> = Vec::new();
    for v in objects_rev(tail) {
        let since = v.get("time").and_then(time_ms);
        let id = v.get("id").and_then(Value::as_str).map(str::to_owned);
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "interaction.resolved" => resolved.extend(id),
            "interaction.request" => {
                if !id.is_some_and(|id| resolved.contains(&id)) {
                    return (LiveStatus::Waiting, since);
                }
            }
            "turn.ended" => return (LiveStatus::Idle, since),
            "turn.prompt" | "turn.steer" | "llm.request" | "context.append_message" => {
                return (LiveStatus::Working, since);
            }
            _ => {}
        }
    }
    (LiveStatus::Unknown, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const META: &str = r#"{"type":"metadata","protocol_version":"1.5","min_protocol_version":"1.5","created_at":1762506000000}"#;
    const PROMPT: &str = r#"{"type":"turn.prompt","agentId":"main","input":[{"type":"text","text":"rename the module"}],"origin":"user","turnId":1,"time":1762506001000}"#;
    const REQUEST: &str = r#"{"type":"llm.request","agentId":"main","kind":"loop","provider":"moonshot","model":"kimi-k2.5","toolSelect":true,"time":1762506002000}"#;
    const REPLY: &str = r#"{"type":"context.append_message","agentId":"main","message":{"role":"assistant","content":[{"type":"think","think":"…"},{"type":"text","text":"Renaming."}],"toolCalls":[{"type":"function","id":"c1","name":"Shell","arguments":"{\"command\":\"git mv a b\"}"}],"usage":{"inputOther":300,"output":40,"inputCacheRead":2000,"inputCacheCreation":0}},"time":1762506004000}"#;
    const RECORD: &str = r#"{"type":"usage.record","agentId":"main","model":"kimi-k2.5","usage":{"inputOther":300,"output":40,"inputCacheRead":2000,"inputCacheCreation":0},"usageScope":"turn","time":1762506004001}"#;
    const ENDED: &str = r#"{"type":"turn.ended","agentId":"main","turnId":1,"reason":"completed","time":1762506009000}"#;

    #[test]
    fn wire_collects_prompts_and_counts_tokens_once() {
        let mut acc = Acc::default();
        for l in [META, PROMPT, REQUEST, REPLY, RECORD, ENDED] {
            assert!(acc.line(l.as_bytes()));
        }
        assert_eq!(acc.turns, 1);
        assert_eq!(acc.first_prompt.as_deref(), Some("rename the module"));
        let used = acc.used();
        assert_eq!(used.len(), 1);
        assert_eq!(used[0].1.as_deref(), Some("kimi-k2.5"));
        assert_eq!(used[0].2.total(), 2340);

        let mut records_only = Acc::default();
        for l in [PROMPT, RECORD] {
            records_only.line(l.as_bytes());
        }
        assert_eq!(records_only.used().len(), 1);
    }

    #[test]
    fn wire_becomes_entries() {
        let mut out = Vec::new();
        for l in [META, PROMPT, REQUEST, REPLY, ENDED] {
            parse_line(l.as_bytes(), &mut out);
        }
        assert_eq!(out.len(), 3);
        assert!(matches!(&out[2], Entry::Tool { name, detail, .. }
            if name == "Shell" && detail.as_deref() == Some("git mv a b")));
    }

    #[test]
    fn times_and_live_state() {
        assert_eq!(ms_from_number(1_762_506_001.0), Some(1_762_506_001_000));
        assert_eq!(ms_from_number(1_762_506_001_000.0), Some(1_762_506_001_000));
        assert_eq!(live_from_tail(PROMPT.as_bytes()).0, LiveStatus::Working);
        assert_eq!(
            live_from_tail(format!("{PROMPT}\n{ENDED}").as_bytes()).0,
            LiveStatus::Idle
        );
        let ask = r#"{"type":"interaction.request","agentId":"main","id":"q1","kind":"approval","request":{},"time":1}"#;
        let done =
            r#"{"type":"interaction.resolved","agentId":"main","id":"q1","response":{},"time":2}"#;
        assert_eq!(
            live_from_tail(format!("{REPLY}\n{ask}").as_bytes()).0,
            LiveStatus::Waiting
        );
        assert_eq!(
            live_from_tail(format!("{REPLY}\n{ask}\n{done}").as_bytes()).0,
            LiveStatus::Working
        );
    }

    #[test]
    fn index_last_line_wins_and_last_ms_takes_max() {
        let dir = std::env::temp_dir().join(format!("ym-kimi-idx-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("session_index.jsonl"),
            "{\"sessionId\":\"s1\",\"workDir\":\"/old\"}\n{\"sessionId\":\"s1\",\"workDir\":\"/new\"}\n",
        )
        .unwrap();
        let idx = read_index(&dir);
        assert_eq!(idx["s1"].work_dir.as_deref(), Some("/new"));
        let _ = fs::remove_dir_all(&dir);

        let mut acc = Acc::default();
        acc.line(br#"{"type":"turn.ended","time":1762506009000}"#);
        acc.line(br#"{"type":"turn.ended","time":1762506001000}"#);
        assert_eq!(acc.first_ms, Some(1_762_506_001_000));
        assert_eq!(acc.last_ms, Some(1_762_506_009_000));
    }
}
