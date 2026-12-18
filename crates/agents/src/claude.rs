//! Claude Code: `~/.claude/projects/<encoded-cwd>/<session-uuid>.jsonl`.
//!
//! Layout (Claude Code 2.1, checked 2026-10-02; the format is documented as internal):
//!
//! - one JSONL transcript per session; every line carries `type`, most carry
//!   `timestamp`, `cwd`, `gitBranch`, `version`, `sessionId`;
//! - a sidecar directory `<session-uuid>/` next to it holding `subagents/agent-*.jsonl`
//!   (same line format), their `.meta.json`, and `tool-results/`;
//! - `assistant` lines repeat the same `message.usage` once per content block, so usage
//!   is deduplicated by `(message.id, requestId)`, keeping the largest counts;
//! - a resumed or forked session starts a new transcript that copies earlier history,
//!   answers and usage included (same `message.id`, `requestId`, and timestamps; checked
//!   2026-12-18 on a real machine, counts only). [`Vendor::sessions`] therefore shares
//!   one set of counted keys across every transcript under `projects/`: transcripts are
//!   settled oldest first (by their first timestamp, then id), and a later one skips
//!   any answer an earlier one already counted, even when its copy carries larger
//!   counts. Only tokens and usage slots are deduplicated; turns, models, and the
//!   transcript itself stay each session's own. The usage ledger keeps the field-wise
//!   maximum per slot ([`crate::ledger::Ledger::record`]), so a session it recorded
//!   while the copies were still counted keeps those larger numbers (history is not
//!   rewritten), and once the oldest transcript is deleted its copies count on disk
//!   again beside the ledger's record of the original;
//! - titles come from `custom-title` (set by the user) and `ai-title` lines, last wins.
//!
//! Outside `projects/`, Claude Code keeps more per-session data keyed by the session id:
//! `file-history/<id>/` (checkpoints of edited files), `session-env/<id>/`, and
//! `debug/<id>.txt`. They are added to [`Session::paths`] so the size is honest and a
//! prune leaves nothing behind.
//!
//! `projects/<dir>/memory/` and other per-project files are not sessions and are never
//! reported here.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use yardmaster_core::Agent;

use crate::fsutil::{files_with_ext, modified_ms, subdirs, tree_bytes};
use crate::jsonl::for_each_line;
use crate::model::{Scan, Session, SlotSink, TokenTotals};
use crate::transcript::{self, one_line, FIRST_PROMPT_CHARS};
use crate::usage::rfc3339_ms;
use crate::{Error, Result, Vendor};

/// Placeholder model name Claude Code writes for locally generated messages.
const SYNTHETIC_MODEL: &str = "<synthetic>";

/// Reader for a Claude Code data directory.
#[derive(Debug, Clone)]
pub struct ClaudeCode {
    root: PathBuf,
}

impl ClaudeCode {
    /// Read the Claude Code data directory at `root` (normally `~/.claude`).
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl Vendor for ClaudeCode {
    fn agent(&self) -> Agent {
        Agent::ClaudeCode
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn sessions(&self) -> Result<Scan> {
        let projects = self.root.join("projects");
        let mut scan = Scan::default();
        if !projects.is_dir() {
            return Ok(scan);
        }
        let dirs = subdirs(&projects).map_err(|source| Error::Io {
            path: projects.clone(),
            source,
        })?;
        // Every transcript is read before any is settled, so the answers a resumed or
        // forked transcript copied stay with the session that first counted them.
        let mut unsettled = Vec::new();
        for dir in dirs {
            let files = match files_with_ext(&dir, "jsonl") {
                Ok(files) => files,
                Err(err) => {
                    scan.notes
                        .push(format!("Claude Code: cannot list {}: {err}", dir.display()));
                    continue;
                }
            };
            for file in files {
                match read_unsettled(&file) {
                    Ok(read) => unsettled.push(read),
                    Err(err) => scan.notes.push(format!(
                        "Claude Code: cannot read {}: {err}",
                        file.display()
                    )),
                }
            }
        }
        let mut counted = HashSet::new();
        for (mut session, acc) in settle_order(unsettled) {
            acc.finish(&mut session, &mut counted);
            attach_session_data(&self.root, &mut session);
            scan.sessions.push(session);
        }
        note_skipped(&mut scan, "Claude Code");
        scan.sort_newest_first();
        Ok(scan)
    }
}

/// Per-session data Claude Code keeps outside `projects/`, relative to the root; `{}`
/// is the session id.
pub(crate) const SESSION_DATA: [&str; 3] = ["file-history/{}", "session-env/{}", "debug/{}.txt"];

/// Add the per-session files outside `projects/` that exist (links are skipped).
fn attach_session_data(root: &Path, session: &mut Session) {
    if !is_plain_name(&session.id) {
        return;
    }
    for pattern in SESSION_DATA {
        let path = root.join(pattern.replace("{}", &session.id));
        let plain = std::fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_symlink());
        if plain {
            session.bytes = session.bytes.saturating_add(tree_bytes(&path));
            session.paths.push(path);
        }
    }
}

/// A single path component that is not hidden, `.` or `..`.
pub(crate) fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':'])
}

/// Add one note summarising unparsable lines, if any.
pub(crate) fn note_skipped(scan: &mut Scan, vendor: &str) {
    let (lines, files) = scan
        .sessions
        .iter()
        .filter(|s| s.skipped_lines > 0)
        .fold((0u64, 0u32), |(l, f), s| {
            (l + u64::from(s.skipped_lines), f + 1)
        });
    if lines > 0 {
        scan.notes.push(format!(
            "{vendor}: skipped {lines} unreadable line{} in {files} session{}",
            if lines == 1 { "" } else { "s" },
            if files == 1 { "" } else { "s" },
        ));
    }
}

/// Read one transcript plus its sidecar directory, on its own: answers it shares with
/// other transcripts (a resumed or forked session) are counted here too. A scan of the
/// whole folder ([`Vendor::sessions`]) counts each answer once.
///
/// # Errors
///
/// The transcript itself cannot be opened or read.
pub fn read_session(transcript: &Path) -> std::io::Result<Session> {
    let (mut session, acc) = read_unsettled(transcript)?;
    acc.finish(&mut session, &mut HashSet::new());
    Ok(session)
}

/// The order transcripts are settled in: by first timestamp (none last), then by when
/// the transcript file was created (unknown last), then id, then path, so the oldest
/// session keeps an answer a later one copied, on every run. The creation time breaks
/// the tie when a fork copied the original's first line with its timestamp: the copy is
/// always the newer file, and its `sessionId` is rewritten, so nothing inside the lines
/// tells the two apart.
fn settle_order(mut read: Vec<(Session, Accumulator)>) -> Vec<(Session, Accumulator)> {
    read.sort_by_cached_key(|(session, acc)| {
        (
            acc.started_at
                .as_deref()
                .and_then(rfc3339_ms)
                .unwrap_or(u64::MAX),
            session
                .paths
                .first()
                .map_or(u128::MAX, |path| created_ns(path)),
            session.id.clone(),
            session.paths.first().cloned(),
        )
    });
    read
}

/// When `path` was created, in nanoseconds since the epoch; `u128::MAX` where the file
/// system or platform does not keep a creation time.
fn created_ns(path: &Path) -> u128 {
    std::fs::metadata(path)
        .and_then(|meta| meta.created())
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(u128::MAX, |since| since.as_nanos())
}

/// Read one transcript plus its sidecar directory, leaving its usage to be settled by
/// [`Accumulator::finish`].
fn read_unsettled(transcript: &Path) -> std::io::Result<(Session, Accumulator)> {
    let id = transcript
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut session = Session::new(Agent::ClaudeCode, id, transcript.to_path_buf());
    let mut acc = Accumulator::default();
    session.skipped_lines = for_each_line(transcript, |line| acc.line(line, true))?;
    session.bytes = tree_bytes(transcript);
    session.modified_ms = modified_ms(transcript);

    let sidecar = transcript.with_extension("");
    if sidecar.is_dir() {
        session.bytes = session.bytes.saturating_add(tree_bytes(&sidecar));
        let subagents = sidecar.join("subagents");
        for file in files_with_ext(&subagents, "jsonl").unwrap_or_default() {
            // A subagent that cannot be read only loses its tokens; the parent stays.
            if let Ok(skipped) = for_each_line(&file, |line| acc.line(line, false)) {
                session.subagents += 1;
                session.skipped_lines = session.skipped_lines.saturating_add(skipped);
                if modified_ms(&file) > session.modified_ms {
                    session.modified_ms = modified_ms(&file);
                }
            }
        }
        session.paths.push(sidecar);
    }
    Ok((session, acc))
}

/// State gathered while reading a transcript and its subagents.
#[derive(Default)]
struct Accumulator {
    started_at: Option<String>,
    last_activity_at: Option<String>,
    cwd: Option<String>,
    git_branch: Option<String>,
    version: Option<String>,
    custom_title: Option<String>,
    ai_title: Option<String>,
    first_prompt: Option<String>,
    turns: u32,
    models: BTreeSet<String>,
    /// Usage per `(message.id, requestId)`; Claude repeats it per content block.
    usage: HashMap<String, Answer>,
    /// Usage on messages without an id (older versions); summed as is.
    unkeyed: Vec<Answer>,
}

/// One answer's usage, with when it was written and which model wrote it.
#[derive(Default)]
struct Answer {
    tokens: TokenTotals,
    at_ms: Option<u64>,
    model: Option<String>,
}

impl Accumulator {
    /// Fold one line in. `main` is false for subagent transcripts, which contribute
    /// tokens, models, and activity but not the session's identity or turn count.
    fn line(&mut self, bytes: &[u8], main: bool) -> bool {
        let Ok(line) = serde_json::from_slice::<Line>(bytes) else {
            return false;
        };
        if let Some(ts) = line.timestamp.as_deref().filter(|t| !t.is_empty()) {
            if main && self.started_at.is_none() {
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
        if main {
            set_if_some(&mut self.cwd, line.cwd);
            set_if_some(&mut self.cwd, line.relocated_cwd);
            set_if_some(&mut self.git_branch, line.git_branch);
            set_if_some(&mut self.version, line.version);
            set_if_some(&mut self.custom_title, line.custom_title);
            set_if_some(&mut self.ai_title, line.ai_title);
        }
        match line.kind.as_deref() {
            Some("user") => {
                let is_prompt = line
                    .message
                    .as_ref()
                    .is_some_and(|m| m.content == ContentKind::Text);
                if main && is_prompt && !line.is_meta && !line.is_sidechain {
                    self.turns += 1;
                    if self.first_prompt.is_none() {
                        self.first_prompt = transcript::claude_prompt(bytes);
                    }
                }
            }
            Some("assistant") => {
                if let Some(message) = line.message {
                    let at_ms = line.timestamp.as_deref().and_then(rfc3339_ms);
                    self.assistant(message, line.request_id, at_ms);
                }
            }
            _ => {}
        }
        true
    }

    fn assistant(&mut self, message: Message, request_id: Option<String>, at_ms: Option<u64>) {
        let model = message
            .model
            .filter(|m| !m.is_empty() && m != SYNTHETIC_MODEL);
        if let Some(model) = &model {
            self.models.insert(model.clone());
        }
        let Some(usage) = message.usage else {
            return;
        };
        let tokens = usage.totals();
        match message.id {
            Some(id) => {
                let key = format!("{id}:{}", request_id.unwrap_or_default());
                let answer = self.usage.entry(key).or_default();
                answer.tokens = answer.tokens.max(tokens);
                answer.at_ms = answer.at_ms.or(at_ms);
                if answer.model.is_none() {
                    answer.model = model;
                }
            }
            None => self.unkeyed.push(Answer {
                tokens,
                at_ms,
                model,
            }),
        }
    }

    /// Fill `session` in. `counted` holds the `(message.id, requestId)` keys sessions
    /// settled earlier already counted: those answers are left out of this session's
    /// tokens and slots (a resumed or forked transcript copies them), and this
    /// session's keys are added.
    fn finish(self, session: &mut Session, counted: &mut HashSet<String>) {
        session.started_at = self.started_at;
        session.last_activity_at = self.last_activity_at;
        session.cwd = self.cwd.map(PathBuf::from);
        session.git_branch = self.git_branch;
        session.agent_version = self.version;
        session.title = self.custom_title.or(self.ai_title);
        session.first_prompt = self.first_prompt.map(|p| one_line(&p, FIRST_PROMPT_CHARS));
        session.turns = self.turns;
        session.models = self.models.into_iter().collect();
        // An answer without a timestamp counts at the transcript's last write.
        let fallback_ms = session.modified_ms.unwrap_or(0);
        let mut tokens = TokenTotals::default();
        let mut slots = SlotSink::default();
        let keyed = self
            .usage
            .into_iter()
            .filter_map(|(key, answer)| counted.insert(key).then_some(answer));
        for answer in self.unkeyed.into_iter().chain(keyed) {
            tokens.add(&answer.tokens);
            slots.add(
                answer.at_ms.unwrap_or(fallback_ms),
                answer.model.as_deref(),
                &answer.tokens,
            );
        }
        session.tokens = tokens;
        session.usage = slots.into_slots();
    }
}

fn set_if_some(slot: &mut Option<String>, value: Option<String>) {
    if let Some(v) = value.filter(|v| !v.is_empty()) {
        *slot = Some(v);
    }
}

/// The fields of a transcript line this adapter reads; everything else is skipped by
/// serde without allocation.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    cwd: Option<String>,
    git_branch: Option<String>,
    version: Option<String>,
    #[serde(default)]
    is_meta: bool,
    #[serde(default)]
    is_sidechain: bool,
    request_id: Option<String>,
    message: Option<Message>,
    ai_title: Option<String>,
    custom_title: Option<String>,
    relocated_cwd: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
    #[serde(default)]
    content: ContentKind,
}

#[derive(Deserialize)]
struct Usage {
    input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    output_tokens_details: Option<OutputDetails>,
}

#[derive(Deserialize)]
struct OutputDetails {
    thinking_tokens: Option<u64>,
}

impl Usage {
    fn totals(&self) -> TokenTotals {
        TokenTotals {
            input: self.input_tokens.unwrap_or(0),
            cache_read: self.cache_read_input_tokens.unwrap_or(0),
            cache_write: self.cache_creation_input_tokens.unwrap_or(0),
            output: self.output_tokens.unwrap_or(0),
            reasoning: self
                .output_tokens_details
                .as_ref()
                .and_then(|d| d.thinking_tokens)
                .unwrap_or(0),
        }
    }
}

/// What a message's `content` is, decided without materialising it: a user prompt is a
/// string or text/image blocks; a tool result is a `tool_result` block.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ContentKind {
    #[default]
    Missing,
    Text,
    ToolResult,
    Other,
}

impl<'de> Deserialize<'de> for ContentKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        deserializer.deserialize_any(ContentVisitor)
    }
}

struct ContentVisitor;

impl<'de> Visitor<'de> for ContentVisitor {
    type Value = ContentKind;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a string or an array of content blocks")
    }

    fn visit_str<E: de::Error>(self, _: &str) -> std::result::Result<ContentKind, E> {
        Ok(ContentKind::Text)
    }

    fn visit_unit<E: de::Error>(self) -> std::result::Result<ContentKind, E> {
        Ok(ContentKind::Missing)
    }

    fn visit_none<E: de::Error>(self) -> std::result::Result<ContentKind, E> {
        Ok(ContentKind::Missing)
    }

    fn visit_seq<A: SeqAccess<'de>>(
        self,
        mut seq: A,
    ) -> std::result::Result<ContentKind, A::Error> {
        let mut kind = ContentKind::Other;
        while let Some(block) = seq.next_element::<Block>()? {
            match block.kind.as_deref() {
                Some("tool_result") => kind = ContentKind::ToolResult,
                Some("text" | "image" | "document") if kind != ContentKind::ToolResult => {
                    kind = ContentKind::Text;
                }
                _ => {}
            }
        }
        Ok(kind)
    }

    fn visit_map<A: MapAccess<'de>>(
        self,
        mut map: A,
    ) -> std::result::Result<ContentKind, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(ContentKind::Other)
    }
}

#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type")]
    kind: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(json: &str) -> ContentKind {
        serde_json::from_str::<Message>(&format!(r#"{{"content":{json}}}"#))
            .unwrap()
            .content
    }

    #[test]
    fn classifies_content_without_materialising_it() {
        assert_eq!(kind(r#""hello""#), ContentKind::Text);
        assert_eq!(kind(r#"[{"type":"text","text":"hi"}]"#), ContentKind::Text);
        assert_eq!(
            kind(r#"[{"type":"tool_result","content":[{"type":"text"}]}]"#),
            ContentKind::ToolResult
        );
        assert_eq!(
            kind(r#"[{"type":"text"},{"type":"tool_result"}]"#),
            ContentKind::ToolResult
        );
        assert_eq!(kind(r#"[{"type":"thinking"}]"#), ContentKind::Other);
        assert_eq!(kind("null"), ContentKind::Missing);
        assert_eq!(kind(r#"{"a":1}"#), ContentKind::Other);
    }

    #[test]
    fn repeated_usage_is_counted_once_with_the_largest_values() {
        let mut acc = Accumulator::default();
        let line = |out: u64| {
            format!(
                r#"{{"type":"assistant","requestId":"r1","message":{{"id":"m1","model":"claude-x","usage":{{"input_tokens":10,"output_tokens":{out},"cache_read_input_tokens":100}}}}}}"#
            )
        };
        assert!(acc.line(line(1).as_bytes(), true));
        assert!(acc.line(line(7).as_bytes(), true));
        let mut s = Session::new(Agent::ClaudeCode, "s".into(), PathBuf::from("s"));
        acc.finish(&mut s, &mut HashSet::new());
        assert_eq!(s.tokens.input, 10);
        assert_eq!(s.tokens.output, 7);
        assert_eq!(s.tokens.cache_read, 100);
        assert_eq!(s.models, vec!["claude-x".to_owned()]);
    }

    #[test]
    fn custom_title_beats_ai_title_and_last_wins() {
        let mut acc = Accumulator::default();
        for l in [
            r#"{"type":"ai-title","aiTitle":"first"}"#,
            r#"{"type":"custom-title","customTitle":"mine"}"#,
            r#"{"type":"ai-title","aiTitle":"second"}"#,
        ] {
            assert!(acc.line(l.as_bytes(), true));
        }
        let mut s = Session::new(Agent::ClaudeCode, "s".into(), PathBuf::from("s"));
        acc.finish(&mut s, &mut HashSet::new());
        assert_eq!(s.title.as_deref(), Some("mine"));
    }

    #[test]
    fn subagent_lines_do_not_change_identity_or_turns() {
        let mut acc = Accumulator::default();
        let user = r#"{"type":"user","cwd":"/a","message":{"role":"user","content":"hi"}}"#;
        assert!(acc.line(user.as_bytes(), true));
        let sub = r#"{"type":"user","cwd":"/b","message":{"role":"user","content":"task"}}"#;
        assert!(acc.line(sub.as_bytes(), false));
        let mut s = Session::new(Agent::ClaudeCode, "s".into(), PathBuf::from("s"));
        acc.finish(&mut s, &mut HashSet::new());
        assert_eq!(s.turns, 1);
        assert_eq!(s.cwd, Some(PathBuf::from("/a")));
    }

    fn answer(at: &str, id: &str, request: &str, input: u64, output: u64) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"{at}","requestId":"{request}","message":{{"id":"{id}","model":"claude-x","usage":{{"input_tokens":{input},"output_tokens":{output}}}}}}}"#
        )
    }

    fn prompt(at: &str) -> String {
        format!(
            r#"{{"type":"user","timestamp":"{at}","message":{{"role":"user","content":"hi"}}}}"#
        )
    }

    /// A resumed or forked transcript copies earlier answers with their ids and
    /// timestamps; a scan counts each answer once, in the session that came first,
    /// whatever order the files are listed in.
    #[test]
    fn answers_copied_into_a_later_transcript_count_once() {
        let root = std::env::temp_dir().join(format!("ym-claude-fork-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // The later session's folder sorts first, so listing order cannot decide.
        let (fork_dir, orig_dir) = (root.join("projects/a"), root.join("projects/b"));
        std::fs::create_dir_all(&fork_dir).unwrap();
        std::fs::create_dir_all(&orig_dir).unwrap();
        let original = [
            prompt("2026-12-01T10:00:00Z"),
            answer("2026-12-01T10:00:05Z", "m1", "r1", 100, 10),
            prompt("2026-12-01T10:01:00Z"),
            answer("2026-12-01T10:01:05Z", "m2", "r2", 200, 20),
        ];
        std::fs::write(orig_dir.join("orig.jsonl"), original.join("\n")).unwrap();
        let fork = [
            prompt("2026-12-02T09:00:00Z"),
            // Copied history: same ids and timestamps, here even larger counts.
            answer("2026-12-01T10:00:05Z", "m1", "r1", 100, 99),
            answer("2026-12-01T10:01:05Z", "m2", "r2", 200, 20),
            prompt("2026-12-02T09:01:00Z"),
            answer("2026-12-02T09:01:05Z", "m3", "r3", 300, 30),
        ];
        std::fs::write(fork_dir.join("fork.jsonl"), fork.join("\n")).unwrap();

        let scan = ClaudeCode::at(&root).sessions().unwrap();
        let alone = read_session(&fork_dir.join("fork.jsonl")).unwrap();
        let _ = std::fs::remove_dir_all(&root);

        let by_id = |id: &str| scan.sessions.iter().find(|s| s.id == id).unwrap();
        let (orig, fork) = (by_id("orig"), by_id("fork"));
        assert_eq!((orig.tokens.input, orig.tokens.output), (300, 30));
        assert_eq!((fork.tokens.input, fork.tokens.output), (300, 30));
        let slots: u64 = fork.usage.iter().map(|u| u.tokens.total()).sum();
        assert_eq!(slots, 330, "only the fork's own answer lands in its slots");
        // Everything else stays the fork's own.
        assert_eq!(fork.turns, 2);
        assert_eq!(fork.models, vec!["claude-x".to_owned()]);
        // Read on its own, the fork counts everything it holds.
        assert_eq!(alone.tokens.input, 600);
    }

    #[test]
    fn transcripts_settle_oldest_first_and_without_a_timestamp_last() {
        let read = |id: &str, at: Option<&str>| {
            let acc = Accumulator {
                started_at: at.map(str::to_owned),
                ..Accumulator::default()
            };
            (
                Session::new(Agent::ClaudeCode, id.into(), PathBuf::from(id)),
                acc,
            )
        };
        let order: Vec<String> = settle_order(vec![
            read("none", None),
            read("late", Some("2026-12-02T00:00:00Z")),
            read("b", Some("2026-12-01T00:00:00Z")),
            read("a", Some("2026-12-01T00:00:00.000Z")),
        ])
        .into_iter()
        .map(|(s, _)| s.id)
        .collect();
        assert_eq!(order, ["a", "b", "late", "none"]);
    }

    #[test]
    fn a_fork_with_the_same_first_timestamp_settles_after_the_older_file() {
        let dir = std::env::temp_dir().join(format!("ym-claude-settle-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The original's id sorts last, so only the creation time can put it first.
        let original = dir.join("zz-original.jsonl");
        let fork = dir.join("aa-fork.jsonl");
        std::fs::write(&original, "").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(&fork, "").unwrap();
        if created_ns(&original) == u128::MAX || created_ns(&fork) == u128::MAX {
            // No creation time on this file system: the id decides, as before.
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        }
        let read = |id: &str, path: &Path| {
            let acc = Accumulator {
                started_at: Some("2026-12-01T00:00:00Z".to_owned()),
                ..Accumulator::default()
            };
            (
                Session::new(Agent::ClaudeCode, id.into(), path.to_path_buf()),
                acc,
            )
        };
        let order: Vec<String> =
            settle_order(vec![read("aa-fork", &fork), read("zz-original", &original)])
                .into_iter()
                .map(|(s, _)| s.id)
                .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(order, ["zz-original", "aa-fork"]);
    }
}
