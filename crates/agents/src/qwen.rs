//! Qwen Code: `~/.qwen/projects/<folder>/chats/<session id>.jsonl`.
//!
//! Checked 2026-11-07 against the qwen-code sources (Apache-2.0):
//! `chatRecordingService.ts`, `storage.ts`, `paths.ts`, `session-registry.ts`.
//!
//! - `<folder>` is the working folder with every character outside `[A-Za-z0-9]`
//!   turned into `-` (lowercased first on Windows). `QWEN_HOME` moves `~/.qwen`;
//!   `QWEN_RUNTIME_DIR` moves the folder that holds `projects/`.
//! - Each line is a `ChatRecord`: `uuid`, `parentUuid`, `sessionId`, `timestamp`
//!   (RFC 3339), `type` (`user` / `assistant` / `tool_result` / `system`), an optional
//!   `subtype`, `cwd`, `version`, `gitBranch`, `message` (Gemini API content: `role`
//!   and `parts` with `text`, `functionCall`, or `thought`), and on assistant records
//!   `usageMetadata` and `model`. Only a `user` record without a `subtype` is a prompt
//!   (`slash_command`, `cron`, `notification`, … are not). The title is the latest
//!   `system` record with `subtype` = `custom_title` (`systemPayload.customTitle`).
//!   Subagent records carry `isSidechain` and stay in the parent's file.
//! - Beside the transcript, `chats/<id>.runtime.json` describes the running process;
//!   it belongs to the session (Reclaim moves it too).
//! - Live sessions register in `~/.qwen/sessions/<pid>.json` (or `<pid>-<8 hex>.json`
//!   for a process hosting several). Only `sessionId`, `cwd`, and `startedAt` are
//!   read: the record also holds an IPC token, which is never deserialised.
//!
//! Tokens: `promptTokenCount` includes `cachedContentTokenCount`,
//! `toolUsePromptTokenCount` comes on top of the prompt, `thoughtsTokenCount` on top
//! of `candidatesTokenCount`; they are normalised to [`TokenTotals`].

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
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

/// Reader for Qwen Code's runtime folder (the one holding `projects/`).
#[derive(Debug, Clone)]
pub struct QwenCode {
    root: PathBuf,
}

impl QwenCode {
    /// Read the Qwen Code runtime folder at `root` (normally `~/.qwen`).
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl Vendor for QwenCode {
    fn agent(&self) -> Agent {
        Agent::QwenCode
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn sessions(&self) -> Result<Scan> {
        let mut scan = Scan::default();
        let projects = self.root.join("projects");
        if !projects.is_dir() {
            return Ok(scan);
        }
        let folders = subdirs(&projects).map_err(|source| Error::Io {
            path: projects.clone(),
            source,
        })?;
        for folder in folders {
            for path in files_with_ext(&folder.join("chats"), "jsonl").unwrap_or_default() {
                let Some(id) = session_id_of(&path) else {
                    continue;
                };
                match read_session(&path, &id) {
                    Ok(Some(s)) => scan.sessions.push(s),
                    Ok(None) => {}
                    Err(err) => scan
                        .notes
                        .push(format!("Qwen Code: cannot read {}: {err}", path.display())),
                }
            }
        }
        note_skipped(&mut scan, "Qwen Code");
        scan.sort_newest_first();
        Ok(scan)
    }
}

/// Qwen Code's folder name for a working folder.
pub(crate) fn folder_name(cwd: &Path) -> String {
    let text = cwd.to_string_lossy();
    let text = if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.into_owned()
    };
    text.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// An id that can name a file: letters, digits, and `-`, at least eight characters.
pub(crate) fn is_safe_id(id: &str) -> bool {
    id.len() >= 8 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The session id a transcript's file name carries.
fn session_id_of(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    is_safe_id(stem).then(|| stem.to_owned())
}

/// The runtime sidecar of a transcript.
pub(crate) fn runtime_sidecar(transcript: &Path, id: &str) -> Option<PathBuf> {
    Some(transcript.parent()?.join(format!("{id}.runtime.json")))
}

fn read_session(path: &Path, id: &str) -> std::io::Result<Option<Session>> {
    let mut acc = Acc::default();
    let skipped = for_each_line(path, |line| acc.line(line))?;
    if acc.records == 0 {
        return Ok(None);
    }
    let mut s = Session::new(Agent::QwenCode, id.to_owned(), path.to_path_buf());
    s.cwd = acc.cwd.take().map(PathBuf::from);
    s.git_branch = acc.git_branch.take();
    s.agent_version = acc.version.take();
    s.title = acc.title.take();
    s.first_prompt = acc.first_prompt.take();
    s.turns = acc.turns;
    for ts in [acc.first_at.take(), acc.last_at.take()]
        .into_iter()
        .flatten()
    {
        s.saw_timestamp(&ts);
    }
    s.modified_ms = modified_ms(path);
    let fallback = s
        .last_activity_at
        .as_deref()
        .and_then(rfc3339_ms)
        .or(s.modified_ms)
        .unwrap_or(0);
    let mut sink = SlotSink::default();
    for (at, model, tokens) in &acc.usage {
        s.tokens.add(tokens);
        sink.add(at.unwrap_or(fallback), model.as_deref(), tokens);
        if let Some(model) = model.as_ref().filter(|m| !m.is_empty()) {
            if !s.models.contains(model) {
                s.models.push(model.clone());
            }
        }
    }
    s.models.sort();
    s.usage = sink.into_slots();
    s.bytes = fs::metadata(path).map_or(0, |m| m.len());
    if let Some(sidecar) = runtime_sidecar(path, id).filter(|p| p.is_file()) {
        s.bytes = s
            .bytes
            .saturating_add(fs::metadata(&sidecar).map_or(0, |m| m.len()));
        s.paths.push(sidecar);
    }
    s.skipped_lines = skipped;
    Ok(Some(s))
}

/// What one pass over a transcript collects.
#[derive(Debug, Default)]
struct Acc {
    records: u32,
    cwd: Option<String>,
    git_branch: Option<String>,
    version: Option<String>,
    title: Option<String>,
    first_prompt: Option<String>,
    turns: u32,
    first_at: Option<String>,
    last_at: Option<String>,
    usage: Vec<(Option<u64>, Option<String>, TokenTotals)>,
}

/// The fields of a record this module reads.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    subtype: Option<String>,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    git_branch: Option<String>,
    #[serde(default)]
    message: Option<Value>,
    #[serde(default)]
    usage_metadata: Option<Value>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    system_payload: Option<Value>,
}

impl Acc {
    /// `false` when the line is not a record.
    fn line(&mut self, bytes: &[u8]) -> bool {
        let Ok(r) = serde_json::from_slice::<Record>(bytes) else {
            return false;
        };
        self.records = self.records.saturating_add(1);
        if let Some(ts) = r.timestamp.as_deref().filter(|t| !t.is_empty()) {
            if self.first_at.is_none() {
                self.first_at = Some(ts.to_owned());
            }
            let newer =
                self.last_at
                    .as_deref()
                    .is_none_or(|cur| match (rfc3339_ms(ts), rfc3339_ms(cur)) {
                        (Some(a), Some(b)) => a > b,
                        _ => ts > cur,
                    });
            if newer {
                self.last_at = Some(ts.to_owned());
            }
        }
        if r.cwd.as_deref().is_some_and(|c| !c.is_empty()) {
            self.cwd.clone_from(&r.cwd);
        }
        if r.git_branch.as_deref().is_some_and(|b| !b.is_empty()) {
            self.git_branch.clone_from(&r.git_branch);
        }
        if r.version.as_deref().is_some_and(|v| !v.is_empty()) {
            self.version.clone_from(&r.version);
        }
        match (r.kind.as_str(), r.subtype.as_deref()) {
            ("user", None) => {
                if let Some(text) = r.message.as_ref().and_then(prompt_text) {
                    self.turns = self.turns.saturating_add(1);
                    if self.first_prompt.is_none() {
                        self.first_prompt = Some(one_line(&text, FIRST_PROMPT_CHARS));
                    }
                }
            }
            ("assistant", _) => {
                if let Some(tokens) = r.usage_metadata.as_ref().and_then(tokens_of) {
                    let at = r.timestamp.as_deref().and_then(rfc3339_ms);
                    self.usage.push((at, r.model.clone(), tokens));
                }
            }
            ("system", Some("custom_title")) => {
                if let Some(title) = r
                    .system_payload
                    .as_ref()
                    .and_then(|p| p.get("customTitle"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                {
                    self.title = Some(title.to_owned());
                }
            }
            _ => {}
        }
        true
    }
}

/// Gemini-style `usageMetadata`, normalised.
fn tokens_of(u: &Value) -> Option<TokenTotals> {
    let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
    let cached = n("cachedContentTokenCount");
    let thoughts = n("thoughtsTokenCount");
    let t = TokenTotals {
        input: n("promptTokenCount")
            .saturating_add(n("toolUsePromptTokenCount"))
            .saturating_sub(cached),
        cache_read: cached,
        cache_write: 0,
        output: n("candidatesTokenCount").saturating_add(thoughts),
        reasoning: thoughts,
    };
    (t.total() > 0).then_some(t)
}

/// The non-thought `text` parts of a message.
fn parts_text(message: &Value) -> String {
    message
        .get("parts")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter(|p| p.get("thought").and_then(Value::as_bool) != Some(true))
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn prompt_text(message: &Value) -> Option<String> {
    clean_prompt(&parts_text(message))
}

/// Append the entries of one transcript line (for [`crate::transcript`]).
pub(crate) fn parse_line(bytes: &[u8], out: &mut Vec<Entry>) {
    let Ok(r) = serde_json::from_slice::<Record>(bytes) else {
        return;
    };
    let Some(message) = r.message.as_ref() else {
        return;
    };
    let at = r.timestamp.clone();
    match (r.kind.as_str(), r.subtype.as_deref()) {
        ("user", None) => {
            if let Some(text) = prompt_text(message) {
                out.push(Entry::Message {
                    speaker: Speaker::User,
                    text,
                    at,
                });
            }
        }
        ("assistant", _) => {
            let Some(parts) = message.get("parts").and_then(Value::as_array) else {
                return;
            };
            for part in parts {
                if part.get("thought").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    if !text.trim().is_empty() {
                        out.push(Entry::Message {
                            speaker: Speaker::Assistant,
                            text: text.trim().to_owned(),
                            at: at.clone(),
                        });
                    }
                } else if let Some(call) = part.get("functionCall") {
                    if let Some(name) = call
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|n| !n.is_empty())
                    {
                        out.push(Entry::Tool {
                            name: name.to_owned(),
                            detail: call.get("args").and_then(tool_detail),
                            at: at.clone(),
                        });
                    }
                }
            }
        }
        _ => {}
    }
}

/* --- Live -------------------------------------------------------------------------- */

/// The registry fields this module reads; the rest of the record (an IPC token
/// among it) is skipped unread.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Registration {
    session_id: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    started_at: Option<u64>,
}

/// The session process `pid` runs: from its registry record when there is one, else
/// the newest transcript of `cwd` written since `started_ms`.
pub(crate) fn live_for(
    root: &Path,
    runtime: &Path,
    pid: u32,
    cwd: &Path,
    started_ms: Option<u64>,
) -> Option<LiveFound> {
    if let Some(reg) = registration(root, pid) {
        let folder = reg.cwd.as_deref().map_or(cwd, Path::new);
        let path = runtime
            .join("projects")
            .join(folder_name(folder))
            .join("chats")
            .join(format!("{}.jsonl", reg.session_id));
        if path.is_file() {
            return found(path, reg.session_id, reg.started_at.or(started_ms));
        }
    }
    let chats = runtime
        .join("projects")
        .join(folder_name(cwd))
        .join("chats");
    let files = files_with_ext(&chats, "jsonl").ok()?;
    let path = newest_since(files, started_ms)?;
    let id = session_id_of(&path)?;
    found(path, id, started_ms)
}

/// The registry record of `pid` (`<pid>.json`, else the first `<pid>-<8 hex>.json`).
fn registration(root: &Path, pid: u32) -> Option<Registration> {
    let dir = root.join("sessions");
    let mut candidates = vec![dir.join(format!("{pid}.json"))];
    let prefix = format!("{pid}-");
    let mut own: Vec<PathBuf> = files_with_ext(&dir, "json")
        .unwrap_or_default()
        .into_iter()
        .filter(|p| {
            p.file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix(&prefix))
                .is_some_and(|hex| hex.len() == 8 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        })
        .collect();
    own.sort();
    candidates.extend(own);
    candidates.into_iter().find_map(|path| {
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > 64 * 1024 {
            return None;
        }
        let reg: Registration = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
        is_safe_id(&reg.session_id).then_some(reg)
    })
}

fn found(path: PathBuf, id: String, started_ms: Option<u64>) -> Option<LiveFound> {
    let (_, tail) = file_ends(&path)?;
    let (status, since, title) = live_from_tail(&tail);
    Some(LiveFound {
        id,
        title,
        status,
        since_ms: since.or(started_ms),
        transcript: path,
    })
}

/// State from the latest conversation record, title from the latest `custom_title`.
fn live_from_tail(tail: &[u8]) -> (LiveStatus, Option<u64>, Option<String>) {
    let mut title = None;
    let mut state = None;
    for v in objects_rev(tail) {
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        let subtype = v.get("subtype").and_then(Value::as_str);
        if title.is_none() && kind == "system" && subtype == Some("custom_title") {
            title = v
                .get("systemPayload")
                .and_then(|p| p.get("customTitle"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned);
        }
        if state.is_none() {
            let status = match (kind, subtype) {
                ("user", None | Some("mid_turn_user_message")) | ("tool_result", _) => {
                    Some(LiveStatus::Working)
                }
                ("assistant", _) => {
                    let calls = v
                        .get("message")
                        .and_then(|m| m.get("parts"))
                        .and_then(Value::as_array)
                        .is_some_and(|parts| parts.iter().any(|p| p.get("functionCall").is_some()));
                    Some(if calls {
                        LiveStatus::Working
                    } else {
                        LiveStatus::Idle
                    })
                }
                _ => None,
            };
            if let Some(status) = status {
                let since = v
                    .get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(rfc3339_ms);
                state = Some((status, since));
            }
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

    const USER: &str = r#"{"uuid":"u1","parentUuid":null,"sessionId":"5f0c1a2b-0000-4000-8000-000000000001","timestamp":"2026-11-07T10:00:00.000Z","type":"user","cwd":"/w/app","version":"0.9.0","gitBranch":"main","message":{"role":"user","parts":[{"text":"add a test"}]}}"#;
    const CALL: &str = r#"{"uuid":"a1","parentUuid":"u1","sessionId":"5f0c1a2b-0000-4000-8000-000000000001","timestamp":"2026-11-07T10:00:04.000Z","type":"assistant","cwd":"/w/app","version":"0.9.0","model":"qwen3-coder-plus","message":{"role":"model","parts":[{"text":"…","thought":true},{"text":"Running it."},{"functionCall":{"name":"run_shell_command","args":{"command":"npm test"}}}]},"usageMetadata":{"promptTokenCount":1200,"cachedContentTokenCount":1000,"candidatesTokenCount":30,"thoughtsTokenCount":10,"totalTokenCount":1240}}"#;
    const TITLE: &str = r#"{"uuid":"s1","parentUuid":"a1","sessionId":"5f0c1a2b-0000-4000-8000-000000000001","timestamp":"2026-11-07T10:00:05.000Z","type":"system","subtype":"custom_title","cwd":"/w/app","version":"0.9.0","systemPayload":{"customTitle":"Add a test"}}"#;
    const SLASH: &str = r#"{"uuid":"u2","parentUuid":"s1","sessionId":"5f0c1a2b-0000-4000-8000-000000000001","timestamp":"2026-11-07T10:00:06.000Z","type":"user","subtype":"slash_command","cwd":"/w/app","version":"0.9.0","message":{"role":"user","parts":[{"text":"/stats"}]}}"#;

    #[test]
    fn folder_names() {
        if !cfg!(windows) {
            assert_eq!(
                folder_name(Path::new("/Users/me/my_app")),
                "-Users-me-my-app"
            );
        }
    }

    #[test]
    fn records_collect_prompts_tokens_and_title() {
        let mut acc = Acc::default();
        for l in [USER, CALL, TITLE, SLASH] {
            assert!(acc.line(l.as_bytes()));
        }
        assert_eq!(acc.turns, 1);
        assert_eq!(acc.first_prompt.as_deref(), Some("add a test"));
        assert_eq!(acc.title.as_deref(), Some("Add a test"));
        assert_eq!(acc.git_branch.as_deref(), Some("main"));
        let (_, model, t) = &acc.usage[0];
        assert_eq!(model.as_deref(), Some("qwen3-coder-plus"));
        assert_eq!(
            (t.input, t.cache_read, t.output, t.reasoning),
            (200, 1000, 40, 10)
        );
        // Out-of-order older timestamp must not overwrite `last_at`.
        acc.line(br#"{"type":"system","timestamp":"2026-11-07T10:00:01.000Z"}"#);
        assert_eq!(acc.last_at.as_deref(), Some("2026-11-07T10:00:06.000Z"));
    }

    #[test]
    fn lines_become_entries() {
        let mut out = Vec::new();
        for l in [USER, CALL, TITLE, SLASH] {
            parse_line(l.as_bytes(), &mut out);
        }
        let shown: Vec<String> = out
            .iter()
            .map(|e| match e {
                Entry::Message { text, .. } => text.clone(),
                Entry::Tool { name, detail, .. } => {
                    format!("{name}: {}", detail.as_deref().unwrap_or(""))
                }
            })
            .collect();
        assert_eq!(
            shown,
            ["add a test", "Running it.", "run_shell_command: npm test"]
        );
    }

    #[test]
    fn live_state_and_registry() {
        assert_eq!(live_from_tail(CALL.as_bytes()).0, LiveStatus::Working);
        let done = r#"{"type":"assistant","timestamp":"2026-11-07T10:00:09.000Z","message":{"role":"model","parts":[{"text":"Done."}]}}"#;
        let (status, _, title) = live_from_tail(format!("{CALL}\n{TITLE}\n{done}").as_bytes());
        assert_eq!(status, LiveStatus::Idle);
        assert_eq!(title.as_deref(), Some("Add a test"));

        let home = std::env::temp_dir().join(format!("ym-qwen-live-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let root = home.as_path();
        let chats = root
            .join("projects")
            .join(folder_name(Path::new("/w/app")))
            .join("chats");
        fs::create_dir_all(&chats).expect("chats");
        fs::create_dir_all(root.join("sessions")).expect("sessions");
        let id = "5f0c1a2b-0000-4000-8000-000000000001";
        fs::write(
            chats.join(format!("{id}.jsonl")),
            format!("{USER}\n{CALL}\n"),
        )
        .expect("write");
        fs::write(
            root.join("sessions").join("4242-0a1b2c3d.json"),
            format!(r#"{{"schemaVersion":1,"pid":4242,"sessionId":"{id}","cwd":"/w/app","startedAt":1,"ipcToken":"x"}}"#),
        )
        .expect("registry");
        let live = live_for(root, root, 4242, Path::new("/elsewhere"), None).expect("found");
        assert_eq!(live.id, id);
        assert_eq!(live.status, LiveStatus::Working);
        let _ = fs::remove_dir_all(&home);
    }
}
