//! Codex: `~/.codex/sessions/YYYY/MM/DD/rollout-<ts>-<uuid>.jsonl` and
//! `~/.codex/archived_sessions/rollout-*.jsonl`.
//!
//! Two line formats exist (checked 2026-10-02 against Codex 0.35 through 0.153):
//!
//! - **current**: `{timestamp, type, payload}` with `type` one of `session_meta`
//!   (`id`, `cwd`, `cli_version`, `git.branch`, `source`), `turn_context` (`model`,
//!   `cwd`), `event_msg` (`payload.type` = `task_started`, `token_count` with a
//!   cumulative `info.total_token_usage`, …), `response_item`, `compacted`, …;
//! - **legacy** (≤ 0.4x): a first line `{id, timestamp, instructions, git}` without
//!   `type`, then bare response items such as `{type: "message", role: "user"}`.
//!
//! Subagent rollouts carry `source.subagent`; those spawned by a thread name it in
//! `source.subagent.thread_spawn.parent_thread_id` and are folded into the parent.
//! Newer Codex also writes `parent_thread_id` at the top of the meta, for its own
//! helpers too (`{"other": "guardian"}`, `"review"`); that is used when `thread_spawn`
//! is absent. A subagent with no parent at all (a standalone `codex review`) stays a
//! session of its own.
//! Titles come from `session_index.jsonl` (`id` → `thread_name`, last wins). Only
//! `payload`s of the line types read here are parsed; the rest is skipped unallocated.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::value::RawValue;
use yardmaster_core::Agent;

use crate::claude::note_skipped;
use crate::fsutil::{files_with_ext, modified_ms, subdirs, tree_bytes};
use crate::jsonl::for_each_line;
use crate::model::{RateLimits, RateWindow, Scan, Session, SlotSink, TokenTotals};
use crate::transcript::{self, one_line, FIRST_PROMPT_CHARS};
use crate::usage::rfc3339_ms;
use crate::{Error, Result, Vendor};

/// `sessions/YYYY/MM/DD` is three levels deep; one spare level for future layouts.
const MAX_SESSION_DEPTH: usize = 4;

/// Longest parent chain followed when folding subagents (guards against cycles).
const MAX_PARENT_HOPS: usize = 16;

/// Reader for a Codex data directory.
#[derive(Debug, Clone)]
pub struct Codex {
    root: PathBuf,
}

impl Codex {
    /// Read the Codex data directory at `root` (normally `~/.codex`).
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl Vendor for Codex {
    fn agent(&self) -> Agent {
        Agent::Codex
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn sessions(&self) -> Result<Scan> {
        let live_dir = self.root.join("sessions");
        let archive_dir = self.root.join("archived_sessions");
        let mut scan = Scan::default();
        let mut files: Vec<(PathBuf, bool)> = Vec::new();
        if live_dir.is_dir() {
            collect_rollouts(&live_dir, 0, &mut files).map_err(|source| Error::Io {
                path: live_dir.clone(),
                source,
            })?;
        }
        if archive_dir.is_dir() {
            let archived = files_with_ext(&archive_dir, "jsonl").map_err(|source| Error::Io {
                path: archive_dir.clone(),
                source,
            })?;
            files.extend(
                archived
                    .into_iter()
                    .filter(|p| is_rollout(p))
                    .map(|p| (p, true)),
            );
        }
        let titles = read_titles(&self.root.join("session_index.jsonl"));

        let mut read = Vec::with_capacity(files.len());
        for (path, archived) in files {
            match read_rollout(&path) {
                Ok((mut session, parent)) => {
                    session.archived = archived;
                    if let Some(title) = titles.get(&session.id) {
                        session.title = Some(title.clone());
                    }
                    read.push((session, parent));
                }
                Err(err) => scan
                    .notes
                    .push(format!("Codex: cannot read {}: {err}", path.display())),
            }
        }
        scan.sessions = fold_subagents(read);
        note_skipped(&mut scan, "Codex");
        scan.sort_newest_first();
        Ok(scan)
    }
}

/// Callers pass `.jsonl` files only; the name prefix tells rollouts from other files.
pub(crate) fn is_rollout(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("rollout-"))
}

fn collect_rollouts(
    dir: &Path,
    depth: usize,
    out: &mut Vec<(PathBuf, bool)>,
) -> std::io::Result<()> {
    out.extend(
        files_with_ext(dir, "jsonl")?
            .into_iter()
            .filter(|p| is_rollout(p))
            .map(|p| (p, false)),
    );
    if depth < MAX_SESSION_DEPTH {
        for sub in subdirs(dir)? {
            // A single unreadable day directory should not hide the others.
            let _ = collect_rollouts(&sub, depth + 1, out);
        }
    }
    Ok(())
}

/// `id` → `thread_name` from `session_index.jsonl`; missing or broken file → empty.
fn read_titles(path: &Path) -> HashMap<String, String> {
    #[derive(Deserialize)]
    struct Entry {
        id: Option<String>,
        thread_name: Option<String>,
    }
    let mut titles = HashMap::new();
    let _ = for_each_line(path, |line| match serde_json::from_slice::<Entry>(line) {
        Ok(Entry {
            id: Some(id),
            thread_name: Some(name),
        }) if !name.is_empty() => {
            titles.insert(id, name);
            true
        }
        Ok(_) => true,
        Err(_) => false,
    });
    titles
}

/// Fold subagents whose parent was found into that parent's top-most ancestor; keep
/// the others as standalone sessions marked `subagent`.
pub(crate) fn fold_subagents(read: Vec<(Session, Option<String>)>) -> Vec<Session> {
    let index: HashMap<String, usize> = read
        .iter()
        .enumerate()
        .map(|(i, (s, _))| (s.id.clone(), i))
        .collect();
    let parent_of = |i: usize| -> Option<usize> {
        read[i]
            .1
            .as_ref()
            .and_then(|p| index.get(p).copied())
            .filter(|&p| p != i)
    };
    let targets: Vec<Option<usize>> = (0..read.len())
        .map(|i| {
            let mut root = parent_of(i)?;
            for _ in 0..MAX_PARENT_HOPS {
                match parent_of(root) {
                    Some(next) if next != i => root = next,
                    _ => break,
                }
            }
            Some(root).filter(|&r| r != i)
        })
        .collect();
    // A root is never itself a target, so it is still present when children fold in.
    let mut slots: Vec<Option<Session>> = read.into_iter().map(|(s, _)| Some(s)).collect();
    for (i, target) in targets.iter().enumerate() {
        if let Some(root) = *target {
            if targets[root].is_some() {
                continue; // cycle guard: never fold into another child
            }
            if let Some(child) = slots[i].take() {
                if let Some(parent) = slots[root].as_mut() {
                    parent.absorb(child);
                }
            }
        }
    }
    slots.into_iter().flatten().collect()
}

/// Read one rollout file. Returns the session and its parent thread id, if any.
///
/// # Errors
///
/// The file cannot be opened or read.
pub fn read_rollout(path: &Path) -> std::io::Result<(Session, Option<String>)> {
    let mut acc = Accumulator::default();
    let skipped = for_each_line(path, |line| acc.line(line))?;
    let id = acc
        .id
        .take()
        .or_else(|| id_from_file_name(path))
        .unwrap_or_default();
    let mut session = Session::new(Agent::Codex, id, path.to_path_buf());
    session.skipped_lines = skipped;
    session.bytes = tree_bytes(path);
    session.modified_ms = modified_ms(path);
    let parent = acc.finish(&mut session);
    Ok((session, parent))
}

/// The UUID at the end of `rollout-<timestamp>-<uuid>.jsonl`.
fn id_from_file_name(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let start = stem.len().checked_sub(36)?;
    let id = stem.get(start..)?;
    (id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')).then(|| id.to_owned())
}

#[derive(Default)]
struct Accumulator {
    id: Option<String>,
    parent: Option<String>,
    subagent: bool,
    started_at: Option<String>,
    last_activity_at: Option<String>,
    cwd: Option<String>,
    git_branch: Option<String>,
    version: Option<String>,
    models: Vec<String>,
    turns: u32,
    tokens: Option<CodexUsage>,
    first_prompt: Option<String>,
    /// The model of the latest `turn_context`; usage after it is that model's.
    model: Option<String>,
    /// The cumulative counts last turned into slots.
    counted: TokenTotals,
    slots: SlotSink,
    /// Usage events without a timestamp, placed at the file's last write.
    undated: Vec<(Option<String>, TokenTotals)>,
    rate_limits: Option<RateLimits>,
}

impl Accumulator {
    fn line(&mut self, bytes: &[u8]) -> bool {
        let Ok(line) = serde_json::from_slice::<Line<'_>>(bytes) else {
            return false;
        };
        if let Some(ts) = line.timestamp.as_deref() {
            self.saw_timestamp(ts);
        }
        let Some(kind) = line.kind.as_deref() else {
            // Legacy header line: `{id, timestamp, instructions, git}`.
            if self.id.is_none() {
                self.id = line.id;
            }
            if let Some(branch) = line.git.and_then(|g| g.branch) {
                self.git_branch = Some(branch);
            }
            return true;
        };
        let Some(payload) = line.payload else {
            // Legacy response item.
            if kind == "message" && line.role.as_deref() == Some("user") {
                self.turns += 1;
                if self.first_prompt.is_none() {
                    self.first_prompt = transcript::codex_prompt(bytes);
                }
            }
            return true;
        };
        match kind {
            "session_meta" => self.meta(payload),
            "turn_context" => self.turn_context(payload),
            "event_msg" => self.event(payload, line.timestamp.as_deref()),
            "response_item" => {
                // Only until the first prompt is found; the cheap text check skips
                // reasoning, tool calls, and outputs without parsing them.
                if self.first_prompt.is_none() && payload.get().contains("\"role\":\"user\"") {
                    self.first_prompt = transcript::codex_prompt(payload.get().as_bytes());
                }
                true
            }
            _ => true,
        }
    }

    fn saw_timestamp(&mut self, ts: &str) {
        if ts.is_empty() {
            return;
        }
        if self.started_at.is_none() {
            self.started_at = Some(ts.to_owned());
        }
        if self
            .last_activity_at
            .as_deref()
            .is_none_or(|last| ts > last)
        {
            self.last_activity_at = Some(ts.to_owned());
        }
    }

    fn meta(&mut self, payload: &RawValue) -> bool {
        let Ok(meta) = serde_json::from_str::<Meta>(payload.get()) else {
            return false;
        };
        // A forked or resumed rollout may repeat `session_meta`; the first one is ours.
        if self.id.is_none() {
            self.id = meta.id.or(meta.session_id);
            if let Some(source) = meta.source {
                if let Some(sub) = source.get("subagent") {
                    self.subagent = true;
                    self.parent = sub
                        .pointer("/thread_spawn/parent_thread_id")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned);
                }
            }
            // Newer Codex names the parent at the top of the payload, also for its own
            // helpers (`subagent: {"other": "guardian"}`, `"review"`) that have no
            // `thread_spawn`.
            if self.subagent && self.parent.is_none() {
                self.parent = meta.parent_thread_id;
            }
        }
        if let Some(ts) = meta.timestamp.as_deref() {
            self.saw_timestamp(ts);
        }
        set_if_some(&mut self.cwd, meta.cwd);
        set_if_some(&mut self.version, meta.cli_version);
        set_if_some(&mut self.git_branch, meta.git.and_then(|g| g.branch));
        true
    }

    fn turn_context(&mut self, payload: &RawValue) -> bool {
        let Ok(ctx) = serde_json::from_str::<TurnContext>(payload.get()) else {
            return false;
        };
        set_if_some(&mut self.cwd, ctx.cwd);
        if let Some(model) = ctx.model.filter(|m| !m.is_empty()) {
            if !self.models.contains(&model) {
                self.models.push(model.clone());
            }
            self.model = Some(model);
        }
        true
    }

    fn event(&mut self, payload: &RawValue, timestamp: Option<&str>) -> bool {
        let Ok(event) = serde_json::from_str::<Event<'_>>(payload.get()) else {
            return false;
        };
        match event.kind.as_deref() {
            Some("task_started") => self.turns += 1,
            Some("token_count") => {
                let at_ms = timestamp.and_then(rfc3339_ms);
                if let (Some(limits), Some(at_ms)) = (event.rate_limits, at_ms) {
                    self.rate_limits(limits, at_ms);
                }
                let Some(info) = event.info else {
                    return true; // rate-limit-only update
                };
                let Ok(info) = serde_json::from_str::<Info>(info.get()) else {
                    return false;
                };
                // Cumulative: keep the largest total seen (survives compaction).
                if let Some(usage) = info.total_token_usage {
                    let larger = self
                        .tokens
                        .as_ref()
                        .is_none_or(|t| usage.total_tokens >= t.total_tokens);
                    if larger {
                        self.count(usage.totals(), at_ms);
                        self.tokens = Some(usage);
                    }
                }
            }
            _ => {}
        }
        true
    }

    /// Turn the growth of the cumulative counts into a usage event.
    fn count(&mut self, cumulative: TokenTotals, at_ms: Option<u64>) {
        let delta = TokenTotals {
            input: cumulative.input.saturating_sub(self.counted.input),
            cache_read: cumulative
                .cache_read
                .saturating_sub(self.counted.cache_read),
            cache_write: cumulative
                .cache_write
                .saturating_sub(self.counted.cache_write),
            output: cumulative.output.saturating_sub(self.counted.output),
            reasoning: cumulative.reasoning.saturating_sub(self.counted.reasoning),
        };
        self.counted = self.counted.max(cumulative);
        match at_ms {
            Some(ms) => self.slots.add(ms, self.model.as_deref(), &delta),
            None => self.undated.push((self.model.clone(), delta)),
        }
    }

    fn rate_limits(&mut self, raw: &RawValue, at_ms: u64) {
        if self.rate_limits.as_ref().is_some_and(|r| r.at_ms > at_ms) {
            return;
        }
        if let Some(limits) = parse_rate_limits(raw.get(), at_ms) {
            self.rate_limits = Some(limits);
        }
    }

    fn finish(mut self, session: &mut Session) -> Option<String> {
        session.started_at = self.started_at;
        session.last_activity_at = self.last_activity_at;
        session.cwd = self.cwd.map(PathBuf::from);
        session.git_branch = self.git_branch;
        session.agent_version = self.version;
        self.models.sort();
        session.models = self.models;
        session.turns = self.turns;
        session.subagent = self.subagent;
        session.first_prompt = self.first_prompt.map(|p| one_line(&p, FIRST_PROMPT_CHARS));
        // The field-wise largest counts, so the session total equals the sum of its
        // slots (uncached input can shrink between snapshots as more hits the cache).
        session.tokens = self.counted;
        let fallback_ms = session.modified_ms.unwrap_or(0);
        for (model, delta) in &self.undated {
            self.slots.add(fallback_ms, model.as_deref(), delta);
        }
        session.usage = self.slots.into_slots();
        session.rate_limits = self.rate_limits;
        self.parent
    }
}

fn set_if_some(slot: &mut Option<String>, value: Option<String>) {
    if let Some(v) = value.filter(|v| !v.is_empty()) {
        *slot = Some(v);
    }
}

#[derive(Deserialize)]
struct Line<'a> {
    timestamp: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(borrow)]
    payload: Option<&'a RawValue>,
    // Legacy format only.
    id: Option<String>,
    role: Option<String>,
    git: Option<Git>,
}

#[derive(Deserialize)]
struct Git {
    branch: Option<String>,
}

#[derive(Deserialize)]
struct Meta {
    id: Option<String>,
    session_id: Option<String>,
    timestamp: Option<String>,
    cwd: Option<String>,
    cli_version: Option<String>,
    git: Option<Git>,
    source: Option<serde_json::Value>,
    parent_thread_id: Option<String>,
}

#[derive(Deserialize)]
struct TurnContext {
    cwd: Option<String>,
    model: Option<String>,
}

#[derive(Deserialize)]
struct Event<'a> {
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(borrow)]
    info: Option<&'a RawValue>,
    #[serde(borrow)]
    rate_limits: Option<&'a RawValue>,
}

/// The `rate_limits` object of a `token_count` event as [`RateLimits`], windows
/// shortest first; `None` when it has no window with a `used_percent`.
pub(crate) fn parse_rate_limits(raw: &str, at_ms: u64) -> Option<RateLimits> {
    let limits = serde_json::from_str::<CodexRateLimits>(raw).ok()?;
    let mut windows: Vec<RateWindow> = [limits.primary, limits.secondary]
        .into_iter()
        .flatten()
        .filter_map(|w| {
            Some(RateWindow {
                used_percent: w.used_percent?.clamp(0.0, 100.0),
                window_minutes: w.window_minutes,
                resets_at_ms: w.resets_at.map(|s| s.saturating_mul(1000)),
                scope: None,
            })
        })
        .collect();
    if windows.is_empty() {
        return None;
    }
    windows.sort_by_key(|w| w.window_minutes.unwrap_or(u64::MAX));
    Some(RateLimits {
        at_ms,
        plan: limits.plan_type.filter(|p| !p.is_empty()),
        windows,
        source: None,
        resets: None,
    })
}

#[derive(Deserialize)]
struct CodexRateLimits {
    primary: Option<CodexWindow>,
    secondary: Option<CodexWindow>,
    plan_type: Option<String>,
}

#[derive(Deserialize)]
struct CodexWindow {
    used_percent: Option<f64>,
    window_minutes: Option<u64>,
    /// Seconds since the Unix epoch.
    resets_at: Option<u64>,
}

#[derive(Deserialize)]
struct Info {
    total_token_usage: Option<CodexUsage>,
}

#[derive(Deserialize)]
#[allow(clippy::struct_field_names)] // names are Codex's wire format
struct CodexUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    cached_input_tokens: u64,
    #[serde(default)]
    cache_write_input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    reasoning_output_tokens: u64,
    #[serde(default)]
    total_tokens: u64,
}

impl CodexUsage {
    /// Codex follows the OpenAI convention: `input_tokens` includes cached input.
    fn totals(&self) -> TokenTotals {
        TokenTotals {
            input: self.input_tokens.saturating_sub(self.cached_input_tokens),
            cache_read: self.cached_input_tokens,
            cache_write: self.cache_write_input_tokens,
            output: self.output_tokens,
            reasoning: self.reasoning_output_tokens,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, parent: Option<&str>, bytes: u64) -> (Session, Option<String>) {
        let mut s = Session::new(Agent::Codex, id.into(), PathBuf::from(id));
        s.bytes = bytes;
        s.subagent = parent.is_some();
        (s, parent.map(str::to_owned))
    }

    #[test]
    fn folds_children_and_grandchildren_into_the_root() {
        let out = fold_subagents(vec![
            session("child", Some("root"), 2),
            session("root", None, 10),
            session("grandchild", Some("child"), 1),
            session("orphan", Some("missing"), 5),
        ]);
        assert_eq!(out.len(), 2);
        let root = out.iter().find(|s| s.id == "root").unwrap();
        assert_eq!(root.bytes, 13);
        assert_eq!(root.subagents, 2);
        let orphan = out.iter().find(|s| s.id == "orphan").unwrap();
        assert!(orphan.subagent);
    }

    #[test]
    fn helper_subagents_find_their_parent_at_the_top_of_the_meta() {
        let dir = std::env::temp_dir().join(format!("yardmaster-codex-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let line = |id: &str, source: &str, parent: Option<&str>| {
            let parent = parent.map_or(String::new(), |p| format!(r#","parent_thread_id":"{p}""#));
            format!(
                r#"{{"timestamp":"2026-11-10T10:00:00.000Z","type":"session_meta","payload":{{"id":"{id}","session_id":"{id}","timestamp":"2026-11-10T10:00:00.000Z","cwd":"/tmp/demo","source":{source}{parent}}}}}"#
            )
        };
        let cases = [
            (
                "guardian",
                r#"{"subagent":{"other":"guardian"}}"#,
                Some("root"),
            ),
            ("review", r#"{"subagent":"review"}"#, None),
            ("plain", r#""cli""#, Some("ignored-without-subagent")),
        ];
        let mut parents = Vec::new();
        for (id, source, parent) in cases {
            let path = dir.join(format!("{id}.jsonl"));
            std::fs::write(&path, line(id, source, parent) + "\n").unwrap();
            let (session, parent) = read_rollout(&path).unwrap();
            parents.push((session.subagent, parent));
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            parents,
            vec![(true, Some("root".to_owned())), (true, None), (false, None),]
        );
    }

    #[test]
    fn parent_cycles_do_not_lose_sessions() {
        let out = fold_subagents(vec![session("a", Some("b"), 1), session("b", Some("a"), 1)]);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn id_comes_from_the_file_name_when_meta_is_missing() {
        let p = Path::new("rollout-2025-10-10T23-00-11-0199cfb5-a42f-7c62-971c-1cd2c60d576c.jsonl");
        assert_eq!(
            id_from_file_name(p).as_deref(),
            Some("0199cfb5-a42f-7c62-971c-1cd2c60d576c")
        );
        assert_eq!(id_from_file_name(Path::new("rollout-x.jsonl")), None);
    }

    #[test]
    fn cached_input_is_not_counted_twice() {
        let usage = CodexUsage {
            input_tokens: 100,
            cached_input_tokens: 80,
            cache_write_input_tokens: 0,
            output_tokens: 10,
            reasoning_output_tokens: 4,
            total_tokens: 110,
        };
        let t = usage.totals();
        assert_eq!(t.input, 20);
        assert_eq!(t.cache_read, 80);
        assert_eq!(t.total(), 110);
    }
}
