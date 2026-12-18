//! Antigravity: `~/.gemini/antigravity/brain/<id>/.system_generated/logs/transcript.jsonl`.
//!
//! Checked 2026-11-07 against files Antigravity wrote on a real machine (field names
//! and numbers only; fixtures are hand-written). The `agy` CLI writes the same layout
//! to `~/.gemini/antigravity-cli` and the Antigravity IDE to `~/.gemini/antigravity-ide`
//! (checked 2026-12-05), and T3 Code gives the sessions it runs a private folder of the
//! same layout, `~/.t3/userdata/providers/antigravity/<hash>/antigravity-acp` (checked
//! 2026-12-18; [`crate::paths::t3_antigravity_roots`]); [`crate::vendors`] reads one
//! [`Antigravity`] per folder, for session lists and usage only.
//!
//! - A transcript line is one step: `source` (`USER_EXPLICIT`, `MODEL`, `SYSTEM`),
//!   `type` (`USER_INPUT`, `PLANNER_RESPONSE`, `GENERIC`, …), `created_at` (RFC 3339),
//!   `content`, `tool_calls` (`name`, `args`), and on model steps `input_tokens`
//!   (cached input excluded), `cache_read_tokens`, `output_tokens`. A `MODEL` /
//!   `GENERIC` step is tool output, not a reply. The app's steps name no model; the
//!   CLI's model steps carry `model` (e.g. `gemini-4-neon-xhigh`).
//! - `conversation_summaries.db` (SQLite, opened read-only) holds each conversation's
//!   `title`, `workspace_uris` (a JSON array of `file://` folders), and
//!   `parent_conversation_id` (subagents are folded into their parent). Only those
//!   columns are read.
//! - `conversations/<id>.db` holds the same conversation as opaque protobuf blobs
//!   beside data that must never be read (`executor_metadata`); it is counted in the
//!   session's size and never opened. OAuth files in `~/.gemini` are never touched.
//!
//! Antigravity has no command to resume a conversation from a shell and no
//! per-conversation process, so its sessions are never live, and Reclaim does not move
//! them yet (how Antigravity reacts to a missing conversation database is unknown).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;
use yardmaster_core::Agent;

use crate::claude::note_skipped;
use crate::cursor::file_uri_path;
use crate::fsutil::{modified_ms, subdirs, tree_bytes};
use crate::jsonl::for_each_line;
use crate::model::{Session, SlotSink, TokenTotals};
use crate::transcript::{clean_prompt, one_line, tool_detail, Entry, Speaker, FIRST_PROMPT_CHARS};
use crate::usage::rfc3339_ms;
use crate::{Error, Result, Scan, Vendor};

/// The summaries database, relative to the root.
const SUMMARIES: &str = "conversation_summaries.db";

/// Reader for an Antigravity directory.
#[derive(Debug, Clone)]
pub struct Antigravity {
    root: PathBuf,
}

impl Antigravity {
    /// Read the Antigravity directory at `root` (normally `~/.gemini/antigravity`).
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

/// What the summaries database says about one conversation.
#[derive(Debug, Default, Clone)]
struct Summary {
    title: Option<String>,
    cwd: Option<PathBuf>,
    parent: Option<String>,
}

impl Vendor for Antigravity {
    fn agent(&self) -> Agent {
        Agent::Antigravity
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn sessions(&self) -> Result<Scan> {
        let brain = self.root.join("brain");
        let mut scan = Scan::default();
        if !brain.is_dir() {
            return Ok(scan);
        }
        let dirs = subdirs(&brain).map_err(|source| Error::Io {
            path: brain.clone(),
            source,
        })?;
        let summaries = match read_summaries(&self.root.join(SUMMARIES)) {
            Ok(map) => map,
            Err(err) => {
                scan.notes.push(format!("Antigravity: {err}"));
                HashMap::new()
            }
        };
        let mut sessions: Vec<(Session, Option<String>)> = Vec::new();
        for dir in dirs {
            let Some(id) = dir.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            let path = transcript_path(&dir);
            if !path.is_file() {
                continue;
            }
            let summary = summaries.get(&id).cloned().unwrap_or_default();
            match read_session(&self.root, &id, &path, &summary) {
                Ok(mut s) => {
                    s.subagent = summary.parent.is_some();
                    sessions.push((s, summary.parent));
                }
                Err(err) => scan.notes.push(format!(
                    "Antigravity: cannot read {}: {err}",
                    path.display()
                )),
            }
        }
        scan.sessions = crate::codex::fold_subagents(sessions);
        note_skipped(&mut scan, "Antigravity");
        scan.sort_newest_first();
        Ok(scan)
    }
}

fn transcript_path(dir: &Path) -> PathBuf {
    dir.join(".system_generated")
        .join("logs")
        .join("transcript.jsonl")
}

/// Title, folder, and parent per conversation id; empty when the database is missing.
fn read_summaries(db: &Path) -> Result<HashMap<String, Summary>> {
    let mut out = HashMap::new();
    if !db.is_file() {
        return Ok(out);
    }
    let conn = crate::opencode::open(db)?;
    let err = |e: &rusqlite::Error| crate::opencode::db_error(db, e);
    let columns: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT name FROM pragma_table_info('conversation_summaries')")
            .map_err(|e| err(&e))?;
        let names = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| err(&e))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| err(&e))?;
        names
    };
    let has = |c: &str| columns.iter().any(|n| n == c);
    if !has("conversation_id") {
        return Ok(out);
    }
    // Only these columns, by name: nothing else in the row is read.
    let pick = |c: &str| {
        if has(c) {
            c.to_owned()
        } else {
            "NULL".to_owned()
        }
    };
    let sql = format!(
        "SELECT conversation_id, {}, {}, {} FROM conversation_summaries",
        pick("title"),
        pick("workspace_uris"),
        pick("parent_conversation_id"),
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| err(&e))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(|e| err(&e))?;
    for row in rows {
        let Ok((Some(id), title, uris, parent)) = row else {
            continue;
        };
        out.insert(
            id,
            Summary {
                title: title.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()),
                cwd: uris.as_deref().and_then(first_folder),
                parent: parent.filter(|p| !p.is_empty()),
            },
        );
    }
    Ok(out)
}

/// The first local folder of a `workspace_uris` JSON array.
fn first_folder(uris: &str) -> Option<PathBuf> {
    serde_json::from_str::<Vec<String>>(uris)
        .ok()?
        .iter()
        .find_map(|u| file_uri_path(u))
}

fn read_session(root: &Path, id: &str, path: &Path, summary: &Summary) -> std::io::Result<Session> {
    let mut s = Session::new(Agent::Antigravity, id.to_owned(), path.to_path_buf());
    s.title.clone_from(&summary.title);
    s.cwd.clone_from(&summary.cwd);
    let mut sink = SlotSink::default();
    let mut entries = Vec::new();
    let mut steps: Vec<(Option<String>, Option<String>, TokenTotals)> = Vec::new();
    s.skipped_lines = for_each_line(path, |line| {
        let Ok(step) = serde_json::from_slice::<Step>(line) else {
            return false;
        };
        step_entries(&step, &mut entries);
        let tokens = step.tokens();
        if tokens.total() > 0 {
            steps.push((step.created_at.clone(), step.model_name(), tokens));
        }
        if let Some(at) = step.created_at.as_deref() {
            s.saw_timestamp(at);
        }
        true
    })?;
    for e in &entries {
        if let Entry::Message {
            speaker: Speaker::User,
            text,
            ..
        } = e
        {
            s.turns = s.turns.saturating_add(1);
            if s.first_prompt.is_none() {
                s.first_prompt = Some(one_line(text, FIRST_PROMPT_CHARS));
            }
        }
    }
    s.modified_ms = modified_ms(path);
    let fallback = s
        .last_activity_at
        .as_deref()
        .and_then(rfc3339_ms)
        .or(s.modified_ms)
        .unwrap_or(0);
    for (at, model, tokens) in &steps {
        s.tokens.add(tokens);
        let at = at.as_deref().and_then(rfc3339_ms).unwrap_or(fallback);
        sink.add(at, model.as_deref(), tokens);
        if let Some(model) = model {
            if !s.models.contains(model) {
                s.models.push(model.clone());
            }
        }
    }
    s.models.sort();
    s.usage = sink.into_slots();
    let brain = root.join("brain").join(id);
    let db = root.join("conversations").join(format!("{id}.db"));
    s.bytes = tree_bytes(&brain).saturating_add(tree_bytes(&db));
    Ok(s)
}

/* --- Records ----------------------------------------------------------------------- */

#[derive(Deserialize)]
struct Step {
    source: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    created_at: Option<String>,
    content: Option<Value>,
    #[serde(default)]
    tool_calls: Vec<ToolCall>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    model: Option<String>,
}

#[derive(Deserialize)]
struct ToolCall {
    name: Option<String>,
    args: Option<Value>,
}

impl Step {
    /// The model that answered, when the step names one.
    fn model_name(&self) -> Option<String> {
        self.model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_owned)
    }

    fn tokens(&self) -> TokenTotals {
        TokenTotals {
            input: self.input_tokens.unwrap_or(0),
            cache_read: self.cache_read_tokens.unwrap_or(0),
            cache_write: 0,
            output: self.output_tokens.unwrap_or(0),
            reasoning: 0,
        }
    }

    fn text(&self) -> String {
        match &self.content {
            Some(Value::String(s)) => s.trim().to_owned(),
            _ => String::new(),
        }
    }
}

fn step_entries(step: &Step, out: &mut Vec<Entry>) {
    let at = step.created_at.clone();
    match (step.source.as_deref(), step.kind.as_deref()) {
        (Some("USER_EXPLICIT"), _) => {
            if let Some(text) = clean_prompt(&step.text()) {
                out.push(Entry::Message {
                    speaker: Speaker::User,
                    text,
                    at,
                });
            }
        }
        (Some("MODEL"), Some("PLANNER_RESPONSE")) => {
            let text = step.text();
            if !text.is_empty() {
                out.push(Entry::Message {
                    speaker: Speaker::Assistant,
                    text,
                    at: at.clone(),
                });
            }
            for call in &step.tool_calls {
                let Some(name) = call.name.as_deref().filter(|n| !n.is_empty()) else {
                    continue;
                };
                out.push(Entry::Tool {
                    name: name.to_owned(),
                    detail: call.args.as_ref().and_then(args_detail),
                    at: at.clone(),
                });
            }
        }
        _ => {}
    }
}

/// Antigravity's tool arguments use capitalised keys (`CommandLine`, `Path`, …).
fn args_detail(args: &Value) -> Option<String> {
    const KEYS: [&str; 6] = [
        "CommandLine",
        "AbsolutePath",
        "TargetFile",
        "Path",
        "Query",
        "Url",
    ];
    let lowered = KEYS.iter().find_map(|k| {
        args.get(*k)
            .filter(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
            .map(|v| serde_json::json!({ "command": v }))
    });
    lowered
        .as_ref()
        .and_then(tool_detail)
        .or_else(|| tool_detail(args))
}

/// Append the entries of one transcript line (for [`crate::transcript`]).
pub(crate) fn parse_line(bytes: &[u8], out: &mut Vec<Entry>) {
    if let Ok(step) = serde_json::from_slice::<Step>(bytes) {
        step_entries(&step, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_become_entries_and_tokens() {
        let lines = [
            r#"{"source":"USER_EXPLICIT","type":"USER_INPUT","status":"DONE","step_index":0,"created_at":"2026-11-06T10:00:00Z","content":"add a health check"}"#,
            r#"{"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","step_index":1,"created_at":"2026-11-06T10:00:05Z","content":"","thinking":"…","tool_calls":[{"name":"run_command","args":{"CommandLine":"cargo test","WaitMsBeforeAsync":500}}],"input_tokens":120,"output_tokens":30,"cache_read_tokens":4000}"#,
            r#"{"source":"MODEL","type":"GENERIC","status":"DONE","step_index":2,"created_at":"2026-11-06T10:00:09Z","content":"test result: ok"}"#,
            r#"{"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","step_index":3,"created_at":"2026-11-06T10:00:12Z","content":"Added.","input_tokens":10,"output_tokens":5,"cache_read_tokens":4100}"#,
        ];
        let mut out = Vec::new();
        let mut total = TokenTotals::default();
        for l in lines {
            let step: Step = serde_json::from_str(l).unwrap();
            step_entries(&step, &mut out);
            total.add(&step.tokens());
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
            vec!["add a health check", "run_command: cargo test", "Added."]
        );
        assert_eq!(total.input, 130);
        assert_eq!(total.cache_read, 8100);
        assert_eq!(total.output, 35);
    }

    /// The `agy` CLI names the model on each model step; the app's steps do not.
    #[test]
    fn cli_steps_carry_the_model() {
        let dir = std::env::temp_dir().join(format!("ym-agy-cli-{}", std::process::id()));
        let id = "77777777-aaaa-4bbb-8ccc-dddddddddddd";
        let logs = dir.join("brain").join(id).join(".system_generated/logs");
        std::fs::create_dir_all(&logs).unwrap();
        let lines = [
            r#"{"source":"USER_EXPLICIT","type":"USER_INPUT","created_at":"2026-12-05T14:27:22Z","content":"hi"}"#,
            r#"{"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2026-12-05T14:27:30Z","content":"Hello.","model":"gemini-4-neon-xhigh","input_tokens":100,"output_tokens":20,"cache_read_tokens":900}"#,
            r#"{"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2026-12-05T14:28:00Z","content":"More.","model":" ","input_tokens":5,"output_tokens":1,"cache_read_tokens":0}"#,
        ];
        std::fs::write(logs.join("transcript.jsonl"), lines.join("\n")).unwrap();
        let scan = Antigravity::at(&dir).sessions().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let s = &scan.sessions[0];
        assert_eq!(s.models, vec!["gemini-4-neon-xhigh".to_owned()]);
        assert_eq!(s.tokens.total(), 1026);
        let named: u64 = s
            .usage
            .iter()
            .filter(|u| u.model.as_deref() == Some("gemini-4-neon-xhigh"))
            .map(|u| u.tokens.total())
            .sum();
        assert_eq!(named, 1020);
        assert!(
            s.usage.iter().any(|u| u.model.is_none()),
            "a blank model is unnamed"
        );
    }

    #[test]
    fn folders_from_workspace_uris() {
        assert_eq!(
            first_folder(r#"["file:///Users/me/app"]"#),
            Some(PathBuf::from("/Users/me/app"))
        );
        assert_eq!(first_folder("[]"), None);
        assert_eq!(first_folder("not json"), None);
    }

    #[test]
    fn folds_grandchild_subagents_into_root() {
        let dir = std::env::temp_dir().join(format!("ym-agy-grand-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (id, tokens) in [("root", 10), ("child", 20), ("grand", 30)] {
            let logs = dir.join("brain").join(id).join(".system_generated/logs");
            std::fs::create_dir_all(&logs).unwrap();
            let line = format!(
                r#"{{"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2026-12-05T14:27:30Z","content":"ok","input_tokens":{tokens}}}"#
            );
            std::fs::write(logs.join("transcript.jsonl"), format!("{line}\n")).unwrap();
        }
        let db = dir.join(SUMMARIES);
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (conversation_id TEXT, title TEXT, workspace_uris TEXT, parent_conversation_id TEXT);
             INSERT INTO conversation_summaries VALUES ('root', 'Root', '[]', NULL);
             INSERT INTO conversation_summaries VALUES ('child', 'Child', '[]', 'root');
             INSERT INTO conversation_summaries VALUES ('grand', 'Grand', '[]', 'child');",
        )
        .unwrap();
        drop(conn);

        let scan = Antigravity::at(&dir).sessions().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(scan.sessions.len(), 1);
        assert_eq!(scan.sessions[0].id, "root");
        assert!(!scan.sessions[0].subagent);
        assert_eq!(scan.sessions[0].tokens.input, 60);
    }

    /// T3 Code's private Antigravity folder is read like `~/.gemini/antigravity`, for
    /// sessions and usage, and Reclaim refuses everything in it.
    #[test]
    fn t3_code_folders_are_read_and_never_pruned() {
        use crate::prune::{plan_prune, shape_ok, ItemKind, PruneRefusal, Roots, Scope, Selection};

        let home = std::env::temp_dir().join(format!("ym-agy-t3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let providers = home.join(".t3/userdata/providers/antigravity");
        let id = "88888888-aaaa-4bbb-8ccc-dddddddddddd";
        let root = providers.join("0123abcd").join("antigravity-acp");
        let logs = root.join("brain").join(id).join(".system_generated/logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(
            logs.join("transcript.jsonl"),
            r#"{"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2026-12-05T14:27:30Z","content":"ok","model":"gemini-4-neon-high","input_tokens":40,"output_tokens":2}"#,
        )
        .unwrap();
        // A hash folder without `antigravity-acp` and a stray file are not roots.
        std::fs::create_dir_all(providers.join("ffff")).unwrap();
        std::fs::write(providers.join("note.txt"), "x").unwrap();
        // Nor is a link to a real one.
        #[cfg(unix)]
        std::os::unix::fs::symlink(providers.join("0123abcd"), providers.join("linked")).unwrap();

        let roots = crate::paths::t3_antigravity_roots(&home.join(".t3"));
        assert_eq!(roots, vec![root.clone()]);
        let sessions = Antigravity::at(&roots[0]).sessions().unwrap().sessions;
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, id);
        assert_eq!(sessions[0].tokens.total(), 42);

        let prune_roots = Roots {
            gemini: Some(home.join(".gemini")),
            ..Roots::default()
        };
        let selection = Selection {
            ids: vec![id.to_owned()],
            scope: Scope::ALL,
            ..Selection::default()
        };
        let plan = plan_prune(&prune_roots, &sessions, &selection);
        assert!(plan.items().is_empty(), "{:?}", plan.items());
        assert_eq!(plan.refused().len(), 1);
        assert_eq!(plan.refused()[0].reason, PruneRefusal::UnsupportedAgent);
        for path in &sessions[0].paths {
            let rel = path.strip_prefix(&root).unwrap();
            assert!(!shape_ok(ItemKind::Session, &Agent::Antigravity, rel, id));
        }
        assert!(logs.join("transcript.jsonl").is_file());
        let _ = std::fs::remove_dir_all(&home);
    }
}
