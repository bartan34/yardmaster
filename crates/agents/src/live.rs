//! Agent sessions running right now, what state they are in, and what they hold.
//!
//! Sources, in order of trust:
//!
//! - **Claude Code** writes `~/.claude/sessions/<pid>.json` for each live session
//!   (`pid`, `sessionId`, `cwd`, `startedAt`, `entrypoint`, `name`, `status` =
//!   `busy` / `idle` / …, `statusUpdatedAt`). A file counts only when its PID is alive,
//!   looks like Claude Code, and started no later than the session did, so a stale file
//!   whose PID was recycled is ignored.
//! - **Codex** has no such file. A `codex` process is matched to its rollout by the
//!   `CODEX_THREAD_ID` marker its tool processes carry, else by working directory and
//!   modification time; the state comes from the last turn event in the rollout's tail.
//! - **OpenCode** keeps no per-process file. Its newest top-level session in the
//!   process's working directory is read from `opencode.db` (read-only), and the state
//!   from that session's latest messages ([`crate::opencode_live`]); a pending
//!   permission prompt lives in memory, so it never shows as waiting.
//! - **Gemini CLI** keeps no per-process file either. Its newest session file in the
//!   project folder for the process's working directory is read ([`crate::gemini`]):
//!   the id from the first line, the title and state from the last records.
//! - **Qwen Code** registers each live session in `~/.qwen/sessions/<pid>.json`
//!   (only `sessionId` and `startedAt` are read; the record's IPC token never is);
//!   the transcript follows from the id and the working directory, the state from its
//!   last records ([`crate::qwen`]). Without a record, the newest transcript of the
//!   process's folder is used.
//! - **Pi**, **Kimi Code**, and the **Cursor** CLI (`cursor-agent`) keep no
//!   per-process file: the newest session of the process's working directory written
//!   since the process started is read ([`crate::pi`], [`crate::kimi`],
//!   [`crate::cursor`]). Kimi Code records a pending approval, so it can show as
//!   waiting; Cursor records no times, so its state is only working or idle. A chat
//!   in the Cursor editor or in Antigravity has no process of its own and is not live.
//! - **Everything else** (Copilot CLI, Aider, Antigravity's `agy`, …) is found by
//!   process signature only; the state is unknown.
//!
//! Footprint = the root process plus its descendants, plus any tree the session
//! started that has since been reparented ([`crate::leftovers`]): count, resident
//! memory, CPU, and the ports they listen on (joined from a port [`Snapshot`]). Trees
//! whose session has ended are reported as [`LiveScan::leftovers`]. Read-only.

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use yardmaster_core::agent::signature;
use yardmaster_core::{
    Agent, Confidence, ProcessFacts, ProcessScanner, ProcessTable, ProcessTarget, Snapshot,
};

use crate::checkout::{self, Worktree};
use crate::fsutil::{files_with_ext, subdirs};
use crate::leftovers::{self, Leftover};
use crate::opencode::OpenCode;
use crate::opencode_live;
use crate::paths;
use crate::terminal::{self, Terminal};

/// Bytes read from the end of a rollout to find its latest turn event.
const TAIL_BYTES: u64 = 64 * 1024;

/// Descendants whose markers are read to find a Codex thread id.
const MARKER_PROBE: usize = 64;

/// A session started up to this long before its process is still plausible
/// (clock skew between `startedAt` and the kernel's start time).
const START_SLACK_S: u64 = 60;

/// Minimum interval between full Codex rollout directory re-indexes when a live
/// thread's rollout file is not on disk yet.
const ROLLOUT_REINDEX_MIN: Duration = Duration::from_secs(5);

/// What a live session is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveStatus {
    /// Running a turn.
    Working,
    /// Blocked on the user: a permission prompt or a question.
    Waiting,
    /// Finished its turn; the next prompt is the user's.
    Idle,
    /// Running, state not readable for this agent.
    Unknown,
}

/// Processes, memory, CPU, and ports held by a session's process tree.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Footprint {
    /// The root process, every descendant, and detached trees with theirs.
    pub pids: Vec<u32>,
    /// Resident memory summed over `pids`.
    pub memory_bytes: u64,
    /// CPU percent summed over `pids` (100 = one core).
    pub cpu_percent: f32,
    /// Ports any of `pids` listens on, sorted.
    pub ports: Vec<u16>,
    /// Distinct process names below the root, most frequent first, at most eight.
    pub children: Vec<String>,
}

/// One agent session that is running now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveSession {
    /// Which agent.
    pub agent: Agent,
    /// The agent's own process (the root of [`Footprint::pids`]).
    pub pid: u32,
    /// Vendor session id, when known; matches [`crate::Session::id`].
    pub session_id: Option<String>,
    /// Session title as the vendor shows it.
    pub title: Option<String>,
    /// Working directory.
    pub cwd: Option<PathBuf>,
    /// Current state.
    pub status: LiveStatus,
    /// When the state last changed, milliseconds since the Unix epoch.
    pub status_since_ms: Option<u64>,
    /// When the session started, milliseconds since the Unix epoch.
    pub started_at_ms: Option<u64>,
    /// How it was launched (`cli`, `claude-desktop`, `vscode`, `app-server`).
    pub entrypoint: Option<String>,
    /// Transcript file, when found.
    pub transcript: Option<PathBuf>,
    /// The agent's own process as it was seen, for a safe stop.
    pub process: ProcessTarget,
    /// Roots of trees the session started that were reparented away from it.
    pub detached: Vec<ProcessTarget>,
    /// What its process tree holds.
    pub footprint: Footprint,
    /// The terminal (or editor) it runs in, when one can be seen.
    pub terminal: Option<Terminal>,
    /// The linked git worktree it works in, when its folder is one.
    pub worktree: Option<Worktree>,
}

/// Result of one live scan.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LiveScan {
    /// Live sessions, Claude Code first, then by start time.
    pub sessions: Vec<LiveSession>,
    /// Process trees left behind by sessions that are no longer running, largest first.
    pub leftovers: Vec<Leftover>,
    /// When the scan ran, milliseconds since the Unix epoch.
    pub taken_at_ms: u64,
}

impl LiveScan {
    /// How many sessions are blocked on the user.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.sessions
            .iter()
            .filter(|s| s.status == LiveStatus::Waiting)
            .count()
    }
}

/// Stateful scanner: keep one alive so CPU percentages are meaningful and the Codex
/// rollout index is reused.
#[derive(Debug)]
pub struct LiveScanner {
    processes: ProcessScanner,
    claude_root: Option<PathBuf>,
    codex_root: Option<PathBuf>,
    opencode_root: Option<PathBuf>,
    gemini_root: Option<PathBuf>,
    cursor_root: Option<PathBuf>,
    /// Pi's session directory.
    pi_root: Option<PathBuf>,
    /// Qwen Code's directory (registry) and where it writes transcripts.
    qwen_root: Option<PathBuf>,
    qwen_runtime: Option<PathBuf>,
    kimi_root: Option<PathBuf>,
    /// Codex thread id → rollout path, rebuilt when an id is missing (throttled).
    rollouts: HashMap<String, PathBuf>,
    rollouts_indexed_at: Option<Instant>,
    /// Extra protected names from user configuration.
    protected: Vec<String>,
}

impl Default for LiveScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveScanner {
    /// Scanner reading the default vendor directories.
    #[must_use]
    pub fn new() -> Self {
        Self::with_roots(paths::claude_root(), paths::codex_root())
            .with_opencode_root(paths::opencode_root())
            .with_gemini_root(paths::gemini_root())
            .with_root(&Agent::Cursor, paths::cursor_root())
            .with_root(&Agent::Pi, paths::pi_sessions_root())
            .with_root(&Agent::QwenCode, paths::qwen_root())
            .with_qwen_runtime(paths::qwen_runtime_root())
            .with_root(&Agent::KimiCode, paths::kimi_root())
    }

    /// Scanner reading the given vendor directories (tests).
    #[must_use]
    pub fn with_roots(claude_root: Option<PathBuf>, codex_root: Option<PathBuf>) -> Self {
        Self {
            processes: ProcessScanner::new(),
            claude_root,
            codex_root,
            opencode_root: None,
            gemini_root: None,
            cursor_root: None,
            pi_root: None,
            qwen_root: None,
            qwen_runtime: None,
            kimi_root: None,
            rollouts: HashMap::new(),
            rollouts_indexed_at: None,
            protected: Vec::new(),
        }
    }

    /// Read OpenCode's session database from this data directory (`None`: do not).
    #[must_use]
    pub fn with_opencode_root(mut self, root: Option<PathBuf>) -> Self {
        self.opencode_root = root;
        self
    }

    /// Read Gemini CLI's session files from this directory (`None`: do not).
    #[must_use]
    pub fn with_gemini_root(mut self, root: Option<PathBuf>) -> Self {
        self.gemini_root = root;
        self
    }

    /// Read `agent`'s session files from this directory (`None`: do not): Cursor's
    /// `~/.cursor`, Pi's session directory, Qwen Code's `~/.qwen` (also where it writes
    /// transcripts unless [`LiveScanner::with_qwen_runtime`] says otherwise), Kimi
    /// Code's `~/.kimi-code`, Gemini CLI's `~/.gemini`, OpenCode's data directory.
    /// Other agents have no files to read and are ignored.
    #[must_use]
    pub fn with_root(mut self, agent: &Agent, root: Option<PathBuf>) -> Self {
        match agent {
            Agent::Codex => self.codex_root = root,
            Agent::ClaudeCode => self.claude_root = root,
            Agent::OpenCode => self.opencode_root = root,
            Agent::GeminiCli => self.gemini_root = root,
            Agent::Cursor => self.cursor_root = root,
            Agent::Pi => self.pi_root = root,
            Agent::QwenCode => self.qwen_root = root,
            Agent::KimiCode => self.kimi_root = root,
            _ => {}
        }
        self
    }

    /// Where Qwen Code writes transcripts (`QWEN_RUNTIME_DIR`), when not its own
    /// directory.
    #[must_use]
    pub fn with_qwen_runtime(mut self, root: Option<PathBuf>) -> Self {
        self.qwen_runtime = root;
        self
    }

    /// Extra protected names (from `Config`); matching leftovers are never sweepable.
    pub fn set_protected(&mut self, names: Vec<String>) {
        self.protected = names;
    }

    /// Scan processes and vendor files once. Pass the latest port snapshot to fill in
    /// [`Footprint::ports`].
    pub fn scan(&mut self, ports: Option<&Snapshot>) -> LiveScan {
        let mut table = self.processes.all();
        let mut sessions = Vec::new();
        let mut claimed = BTreeSet::new();

        if let Some(root) = self.claude_root.clone() {
            for s in claude_sessions(&root, &table) {
                claimed.insert(s.pid);
                sessions.push(s);
            }
        }
        for (pid, agent) in agent_roots(&table, &claimed) {
            let mut s = from_process(&table, pid, agent);
            if s.agent == Agent::Codex {
                self.codex_details(&mut table, &mut s);
            } else if s.agent == Agent::OpenCode {
                self.opencode_details(&mut s);
            } else {
                self.file_details(&table, &mut s);
            }
            sessions.push(s);
        }
        let session_pids: Vec<u32> = sessions.iter().map(|s| s.pid).collect();
        self.processes.load_markers(&mut table, &session_pids);
        for s in &mut sessions {
            if let Some(facts) = table.get(s.pid) {
                s.process = ProcessTarget::from_facts(facts, &table);
            }
            s.footprint = footprint(&table, &[s.pid], ports);
            s.terminal = terminal::detect(&table, s.pid);
            s.worktree = s.cwd.as_deref().and_then(checkout::worktree_of);
        }

        let claimed: BTreeSet<u32> = sessions
            .iter()
            .flat_map(|s| s.footprint.pids.iter().copied())
            .collect();
        let roots = leftovers::detached_roots(&table, &claimed);
        self.processes.load_markers(&mut table, &roots);
        let found = leftovers::classify(&table, &roots, &sessions, ports, &self.protected);
        for (index, pid) in found.detached {
            if let (Some(s), Some(facts)) = (sessions.get_mut(index), table.get(pid)) {
                s.detached.push(ProcessTarget::from_facts(facts, &table));
            }
        }
        for s in sessions.iter_mut().filter(|s| !s.detached.is_empty()) {
            let roots: Vec<u32> = std::iter::once(s.pid)
                .chain(s.detached.iter().map(|d| d.pid))
                .collect();
            s.footprint = footprint(&table, &roots, ports);
        }
        sessions.sort_by(|a, b| {
            (a.agent != Agent::ClaudeCode)
                .cmp(&(b.agent != Agent::ClaudeCode))
                .then(a.started_at_ms.cmp(&b.started_at_ms))
                .then(a.pid.cmp(&b.pid))
        });
        LiveScan {
            sessions,
            leftovers: found.leftovers,
            taken_at_ms: now_ms(),
        }
    }

    fn codex_details(&mut self, table: &mut ProcessTable, s: &mut LiveSession) {
        let Some(root) = self.codex_root.clone() else {
            return;
        };
        if table
            .get(s.pid)
            .is_some_and(|f| f.cmdline.iter().any(|a| a == "app-server"))
        {
            s.entrypoint = Some("app-server".into());
        }
        let probe: Vec<u32> = table
            .descendants(s.pid)
            .iter()
            .take(MARKER_PROBE)
            .map(|f| f.pid)
            .collect();
        self.processes.load_markers(table, &probe);
        let thread = probe
            .iter()
            .filter_map(|pid| table.get(*pid))
            .find_map(|f| f.markers.get("CODEX_THREAD_ID").cloned())
            .filter(|t| !t.is_empty());

        let started_s = table.get(s.pid).and_then(|f| f.started_at);
        let rollout = match &thread {
            Some(id) => self.rollout_for(&root, id),
            None => newest_rollout_in(&root, s.cwd.as_deref(), started_s),
        };
        if let Some(path) = rollout {
            if let Some(meta) = read_meta(&path) {
                s.session_id = meta.id.or(thread);
            }
            s.status = codex_status(&path).unwrap_or(LiveStatus::Unknown);
            s.transcript = Some(path);
        } else {
            s.session_id = thread;
        }
        if let Some(id) = &s.session_id {
            s.title = codex_title(&root, id);
        }
    }

    /// Session id, title, and state from `opencode.db`; nothing when it is missing.
    fn opencode_details(&self, s: &mut LiveSession) {
        let (Some(root), Some(cwd)) = (&self.opencode_root, s.cwd.as_deref()) else {
            return;
        };
        let db = OpenCode::at(root).database();
        if !db.is_file() {
            return;
        }
        if let Some(found) = opencode_live::newest_in(&db, cwd, s.started_at_ms) {
            s.session_id = Some(found.id);
            s.title = found.title;
            s.status = found.status;
            s.status_since_ms = found.since_ms;
        }
    }

    /// Session id, title, and state from the vendor's session files (Gemini CLI, the
    /// Cursor CLI, Pi, Qwen Code, Kimi Code); nothing when there is none.
    fn file_details(&self, table: &ProcessTable, s: &mut LiveSession) {
        let Some(cwd) = s.cwd.as_deref() else {
            return;
        };
        let started = s.started_at_ms;
        let found = match s.agent {
            Agent::GeminiCli => self
                .gemini_root
                .as_deref()
                .and_then(|r| crate::gemini::newest_in(r, cwd, started)),
            Agent::Cursor => {
                // Only the CLI runs as an agent process; the editor never gets here.
                let cli = table.get(s.pid).is_some_and(|f| {
                    matches!(signature(f), Some((Agent::Cursor, Confidence::Agent)))
                });
                if cli {
                    s.entrypoint = Some("cli".into());
                }
                self.cursor_root
                    .as_deref()
                    .filter(|_| cli)
                    .and_then(|r| crate::cursor::newest_in(r, cwd, started))
            }
            Agent::Pi => self
                .pi_root
                .as_deref()
                .and_then(|r| crate::pi::newest_in(r, cwd, started)),
            Agent::QwenCode => self.qwen_root.as_deref().and_then(|r| {
                let runtime = self.qwen_runtime.as_deref().unwrap_or(r);
                crate::qwen::live_for(r, runtime, s.pid, cwd, started)
            }),
            Agent::KimiCode => self
                .kimi_root
                .as_deref()
                .and_then(|r| crate::kimi::newest_in(r, cwd, started)),
            _ => None,
        };
        if let Some(found) = found {
            s.session_id = Some(found.id);
            s.title = found.title;
            s.status = found.status;
            s.status_since_ms = found.since_ms;
            s.transcript = Some(found.transcript);
        }
    }

    fn rollout_for(&mut self, root: &Path, id: &str) -> Option<PathBuf> {
        if let Some(path) = self.rollouts.get(id) {
            return Some(path.clone());
        }
        let stale = self
            .rollouts_indexed_at
            .is_none_or(|at| at.elapsed() >= ROLLOUT_REINDEX_MIN);
        if stale {
            self.rollouts = index_rollouts(root);
            self.rollouts_indexed_at = Some(Instant::now());
        }
        self.rollouts.get(id).cloned()
    }
}

/// Claude Code sessions from `sessions/*.json` whose process is alive and plausible.
fn claude_sessions(root: &Path, table: &ProcessTable) -> Vec<LiveSession> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct File {
        pid: Option<u32>,
        session_id: Option<String>,
        cwd: Option<String>,
        started_at: Option<u64>,
        entrypoint: Option<String>,
        name: Option<String>,
        status: Option<String>,
        status_updated_at: Option<u64>,
    }
    let dir = root.join("sessions");
    let mut out = Vec::new();
    for path in files_with_ext(&dir, "json").unwrap_or_default() {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(file) = serde_json::from_slice::<File>(&bytes) else {
            continue;
        };
        let Some(pid) = file.pid else {
            continue;
        };
        let Some(facts) = table.get(pid) else {
            continue; // stale file: the process is gone
        };
        if !is_claude(facts)
            || !started_in_time(facts, file.started_at)
            || !table.is_current_user(facts.user.as_deref())
        {
            continue;
        }
        let transcript = file
            .session_id
            .as_deref()
            .and_then(|id| find_claude_transcript(root, id));
        out.push(LiveSession {
            agent: Agent::ClaudeCode,
            pid,
            session_id: file.session_id,
            title: file.name.filter(|n| !n.trim().is_empty()),
            cwd: file.cwd.map(PathBuf::from).or_else(|| facts.cwd.clone()),
            status: claude_status(file.status.as_deref()),
            status_since_ms: file.status_updated_at,
            started_at_ms: file.started_at,
            entrypoint: file.entrypoint,
            transcript,
            process: ProcessTarget::default(),
            detached: Vec::new(),
            footprint: Footprint::default(),
            terminal: None,
            worktree: None,
        });
    }
    out
}

fn is_claude(facts: &ProcessFacts) -> bool {
    matches!(signature(facts), Some((Agent::ClaudeCode, _)))
        || facts.exe_basename().trim_end_matches(".exe") == "claude"
}

/// The process must have started before (or within slack of) the session.
fn started_in_time(facts: &ProcessFacts, session_started_ms: Option<u64>) -> bool {
    match (facts.started_at, session_started_ms) {
        (Some(proc_s), Some(session_ms)) => proc_s <= session_ms / 1000 + START_SLACK_S,
        _ => true,
    }
}

/// Map Claude Code's `status` string. Unknown strings that sound like a block on the
/// user count as waiting; anything else unknown stays unknown.
#[must_use]
pub fn claude_status(status: Option<&str>) -> LiveStatus {
    let Some(s) = status.map(str::to_ascii_lowercase) else {
        return LiveStatus::Unknown;
    };
    match s.as_str() {
        "busy" | "working" | "running" => LiveStatus::Working,
        "idle" | "done" => LiveStatus::Idle,
        "waiting" | "blocked" => LiveStatus::Waiting,
        _ if s.contains("permission") || s.contains("input") || s.contains("approval") => {
            LiveStatus::Waiting
        }
        _ => LiveStatus::Unknown,
    }
}

fn find_claude_transcript(root: &Path, id: &str) -> Option<PathBuf> {
    if !crate::claude::is_plain_name(id) {
        return None;
    }
    let name = format!("{id}.jsonl");
    subdirs(&root.join("projects"))
        .unwrap_or_default()
        .into_iter()
        .map(|dir| dir.join(&name))
        .find(|p| p.is_file())
}

/// Top-most processes that look like an agent (not an editor terminal), same user,
/// not already claimed by a session file. A child of the same agent is not a root.
fn agent_roots(table: &ProcessTable, claimed: &BTreeSet<u32>) -> Vec<(u32, Agent)> {
    let mut out = Vec::new();
    for facts in table.iter() {
        let Some((agent, Confidence::Agent)) = signature(facts) else {
            continue;
        };
        if claimed.contains(&facts.pid)
            || facts.pid == table.current_pid()
            || !table.is_current_user(facts.user.as_deref())
        {
            continue;
        }
        let parent_is_same = facts
            .parent_pid
            .and_then(|p| table.get(p))
            .and_then(signature)
            .is_some_and(|(a, _)| a == agent);
        // A Claude Code process under a claimed session (a subagent or helper) belongs
        // to that session's footprint, not a session of its own.
        let under_claimed = table
            .ancestors(facts.pid)
            .iter()
            .any(|a| claimed.contains(&a.pid));
        if !parent_is_same && !under_claimed {
            out.push((facts.pid, agent));
        }
    }
    out
}

fn from_process(table: &ProcessTable, pid: u32, agent: Agent) -> LiveSession {
    let facts = table.get(pid);
    LiveSession {
        agent,
        pid,
        session_id: None,
        title: None,
        cwd: facts.and_then(|f| f.cwd.clone()),
        status: LiveStatus::Unknown,
        status_since_ms: None,
        started_at_ms: facts.and_then(|f| f.started_at).map(|s| s * 1000),
        entrypoint: None,
        transcript: None,
        process: ProcessTarget::default(),
        detached: Vec::new(),
        footprint: Footprint::default(),
        terminal: None,
        worktree: None,
    }
}

/// Each root plus its descendants, with ports from `ports` and the most common names
/// below the first root (detached roots count as below it).
#[must_use]
pub fn footprint(table: &ProcessTable, roots: &[u32], ports: Option<&Snapshot>) -> Footprint {
    let mut members: Vec<&ProcessFacts> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut names: HashMap<&str, usize> = HashMap::new();
    for (i, root) in roots.iter().enumerate() {
        let tree = table.get(*root).into_iter().chain(table.descendants(*root));
        for (j, f) in tree.enumerate() {
            if !seen.insert(f.pid) {
                continue;
            }
            if i > 0 || j > 0 {
                *names.entry(f.name.as_str()).or_default() += 1;
            }
            members.push(f);
        }
    }
    let pids: Vec<u32> = members.iter().map(|f| f.pid).collect();
    let mut port_list: Vec<u16> = ports
        .map(|snap| {
            snap.entries
                .iter()
                .filter(|e| seen.contains(&e.pid))
                .map(|e| e.port)
                .collect()
        })
        .unwrap_or_default();
    port_list.sort_unstable();
    port_list.dedup();
    let mut children: Vec<(&str, usize)> = names.into_iter().collect();
    children.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    Footprint {
        memory_bytes: members
            .iter()
            .fold(0u64, |acc, f| acc.saturating_add(f.memory_bytes)),
        cpu_percent: members.iter().map(|f| f.cpu_percent).sum(),
        pids,
        ports: port_list,
        children: children
            .into_iter()
            .take(8)
            .map(|(n, _)| n.to_owned())
            .collect(),
    }
}

/* --- Session files ---------------------------------------------------------------- */

/// The session a running agent process works on, as far as its files tell.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LiveFound {
    pub id: String,
    pub title: Option<String>,
    pub status: LiveStatus,
    pub since_ms: Option<u64>,
    pub transcript: PathBuf,
}

/// Bytes read from each end of a live session's file.
pub(crate) const PROBE_BYTES: u64 = 64 * 1024;

/// A session file written up to this long before its process started still counts
/// (clock skew; a resumed session keeps its file).
pub(crate) const FILE_SLACK_MS: u64 = 60_000;

/// The most recently written of `files` that changed since `started_ms` (less
/// [`FILE_SLACK_MS`]).
pub(crate) fn newest_since(
    files: impl IntoIterator<Item = PathBuf>,
    started_ms: Option<u64>,
) -> Option<PathBuf> {
    let mut best: Option<(u64, PathBuf)> = None;
    for file in files {
        let Some(modified) = crate::fsutil::modified_ms(&file) else {
            continue;
        };
        if started_ms.is_some_and(|s| modified.saturating_add(FILE_SLACK_MS) < s) {
            continue;
        }
        if best.as_ref().is_none_or(|(m, _)| modified > *m) {
            best = Some((modified, file));
        }
    }
    best.map(|(_, p)| p)
}

/// The first and last [`PROBE_BYTES`] of a file (the same bytes twice when it is
/// short), so a long session costs the same as a short one. The first piece of a
/// tail is usually a partial line; parsers skip it as unparsable.
pub(crate) fn file_ends(path: &Path) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut head = Vec::new();
    (&mut file).take(PROBE_BYTES).read_to_end(&mut head).ok()?;
    if len <= PROBE_BYTES {
        return Some((head.clone(), head));
    }
    file.seek(SeekFrom::Start(len - PROBE_BYTES)).ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    Some((head, tail))
}

/// JSON objects of `bytes`' lines, last line first; lines that do not parse (the
/// partial first line of a tail) are skipped.
pub(crate) fn objects_rev(bytes: &[u8]) -> impl Iterator<Item = serde_json::Value> + '_ {
    bytes
        .split(|b| *b == b'\n')
        .rev()
        .filter_map(|l| serde_json::from_slice::<serde_json::Value>(l.trim_ascii()).ok())
        .filter(serde_json::Value::is_object)
}

/* --- Codex ---------------------------------------------------------------------- */

#[derive(Deserialize)]
struct MetaLine {
    #[serde(rename = "type")]
    kind: Option<String>,
    payload: Option<MetaPayload>,
}

#[derive(Deserialize)]
struct MetaPayload {
    id: Option<String>,
    cwd: Option<String>,
}

fn read_meta(path: &Path) -> Option<MetaPayload> {
    let file = File::open(path).ok()?;
    // A session_meta line can hold long base instructions; read line 1 up to 1 MiB
    // and decode lossily so a cap landing mid-UTF-8 never rejects a valid line.
    let mut buf = Vec::new();
    BufReader::new(file)
        .take(1024 * 1024)
        .read_until(b'\n', &mut buf)
        .ok()?;
    let line = String::from_utf8_lossy(&buf);
    let line = line.trim_end_matches(['\r', '\n']);
    let parsed: MetaLine = serde_json::from_str(line).ok()?;
    (parsed.kind.as_deref() == Some("session_meta")).then_some(parsed.payload?)
}

fn index_rollouts(root: &Path) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    let mut stack = vec![(root.join("sessions"), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        for file in files_with_ext(&dir, "jsonl").unwrap_or_default() {
            if let Some(id) = file
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.get(s.len().saturating_sub(36)..))
            {
                out.insert(id.to_owned(), file);
            }
        }
        if depth < 4 {
            for sub in subdirs(&dir).unwrap_or_default() {
                stack.push((sub, depth + 1));
            }
        }
    }
    out
}

/// Without a thread id: the most recently written rollout from the last two day
/// directories whose `session_meta.cwd` matches and that changed after the process
/// started.
fn newest_rollout_in(root: &Path, cwd: Option<&Path>, started_s: Option<u64>) -> Option<PathBuf> {
    let cwd = cwd?;
    let mut days: Vec<PathBuf> = Vec::new();
    for year in subdirs(&root.join("sessions")).unwrap_or_default() {
        for month in subdirs(&year).unwrap_or_default() {
            days.extend(subdirs(&month).unwrap_or_default());
        }
    }
    days.sort();
    let mut best: Option<(u64, PathBuf)> = None;
    for day in days.iter().rev().take(2) {
        for file in files_with_ext(day, "jsonl").unwrap_or_default() {
            let Some(modified) = crate::fsutil::modified_ms(&file) else {
                continue;
            };
            if started_s.is_some_and(|s| modified / 1000 + START_SLACK_S < s) {
                continue;
            }
            if best.as_ref().is_some_and(|(m, _)| *m >= modified) {
                continue;
            }
            let same_dir = read_meta(&file)
                .and_then(|m| m.cwd)
                .is_some_and(|c| Path::new(&c) == cwd);
            if same_dir {
                best = Some((modified, file));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// State from the last turn event in the rollout's tail.
fn codex_status(path: &Path) -> Option<LiveStatus> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))
        .ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    codex_status_from_tail(&tail)
}

/// Walk lines from the end and map the first turn-level event found.
#[must_use]
pub fn codex_status_from_tail(tail: &[u8]) -> Option<LiveStatus> {
    #[derive(Deserialize)]
    struct Line {
        #[serde(rename = "type")]
        kind: Option<String>,
        payload: Option<Event>,
    }
    #[derive(Deserialize)]
    struct Event {
        #[serde(rename = "type")]
        kind: Option<String>,
    }
    for raw in tail.split(|b| *b == b'\n').rev() {
        let Ok(line) = serde_json::from_slice::<Line>(raw.trim_ascii()) else {
            continue; // the first piece of the tail is usually a partial line
        };
        if line.kind.as_deref() != Some("event_msg") {
            continue;
        }
        let Some(kind) = line.payload.and_then(|p| p.kind) else {
            continue;
        };
        let status = match kind.as_str() {
            "task_started" => LiveStatus::Working,
            "task_complete" | "turn_aborted" | "shutdown_complete" => LiveStatus::Idle,
            k if k.ends_with("approval_request")
                || k.contains("request_user_input")
                || k.contains("elicitation") =>
            {
                LiveStatus::Waiting
            }
            _ => continue,
        };
        return Some(status);
    }
    None
}

fn codex_title(root: &Path, id: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Entry {
        id: Option<String>,
        thread_name: Option<String>,
    }
    let text = std::fs::read_to_string(root.join("session_index.jsonl")).ok()?;
    text.lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Entry>(l).ok())
        .find(|e| e.id.as_deref() == Some(id))
        .and_then(|e| e.thread_name)
        .filter(|n| !n.trim().is_empty())
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use yardmaster_core::{BindScope, Category, Classification, PortEntry, Protocol};

    use super::*;

    fn facts(pid: u32, parent: Option<u32>, name: &str, exe: &str, started: u64) -> ProcessFacts {
        ProcessFacts {
            pid,
            parent_pid: parent,
            name: name.into(),
            exe: Some(PathBuf::from(exe)),
            cmdline: vec![exe.into()],
            cwd: Some(PathBuf::from("/work/app")),
            started_at: Some(started),
            user: Some("501".into()),
            cpu_percent: 1.5,
            memory_bytes: 100,
            markers: BTreeMap::new(),
        }
    }

    fn port(pid: u32, port: u16) -> PortEntry {
        PortEntry {
            port,
            protocol: Protocol::Tcp,
            pid,
            process_name: "node".into(),
            exe: None,
            cmdline: Vec::new(),
            cwd: None,
            bind_addrs: vec!["127.0.0.1".parse().unwrap()],
            scope: BindScope::Loopback,
            cwd_exists: true,
            started_at: None,
            memory_bytes: 0,
            cpu_percent: 0.0,
            user: None,
            same_user: true,
            parent_pid: None,
            project: None,
            agent: None,
            classification: Classification {
                category: Category::Dev,
                hidden_by_default: false,
                helper_port: false,
                protected_by_default: false,
            },
            orphan: None,
        }
    }

    #[test]
    fn claude_status_strings() {
        assert_eq!(claude_status(Some("busy")), LiveStatus::Working);
        assert_eq!(claude_status(Some("idle")), LiveStatus::Idle);
        assert_eq!(claude_status(Some("waiting")), LiveStatus::Waiting);
        assert_eq!(
            claude_status(Some("awaiting_permission")),
            LiveStatus::Waiting
        );
        assert_eq!(claude_status(Some("something-new")), LiveStatus::Unknown);
        assert_eq!(claude_status(None), LiveStatus::Unknown);
    }

    #[test]
    fn codex_tail_reads_the_last_turn_event() {
        let tail = br#"ial line that was cut"}
{"timestamp":"t","type":"event_msg","payload":{"type":"task_started"}}
{"timestamp":"t","type":"response_item","payload":{"type":"message"}}
{"timestamp":"t","type":"event_msg","payload":{"type":"token_count","info":null}}
"#;
        assert_eq!(codex_status_from_tail(tail), Some(LiveStatus::Working));
        let done = br#"{"type":"event_msg","payload":{"type":"task_started"}}
{"type":"event_msg","payload":{"type":"task_complete"}}"#;
        assert_eq!(codex_status_from_tail(done), Some(LiveStatus::Idle));
        let ask = br#"{"type":"event_msg","payload":{"type":"exec_approval_request"}}"#;
        assert_eq!(codex_status_from_tail(ask), Some(LiveStatus::Waiting));
        assert_eq!(codex_status_from_tail(b"{}\n"), None);
    }

    #[test]
    fn footprint_sums_the_tree_and_joins_ports() {
        let table = ProcessTable::from_facts(
            vec![
                facts(100, Some(1), "claude", "/bin/claude", 10),
                facts(101, Some(100), "node", "/bin/node", 11),
                facts(102, Some(101), "node", "/bin/node", 12),
                facts(103, Some(100), "zsh", "/bin/zsh", 13),
                facts(200, Some(1), "node", "/bin/node", 14),
            ],
            999,
        );
        let snap = Snapshot {
            taken_at_ms: 0,
            entries: vec![port(102, 5173), port(200, 3000), port(101, 5173)],
            notes: Vec::new(),
        };
        let fp = footprint(&table, &[100], Some(&snap));
        assert_eq!(fp.pids.len(), 4);
        assert_eq!(fp.memory_bytes, 400);
        assert_eq!(fp.ports, vec![5173]);
        assert_eq!(fp.children, vec!["node".to_owned(), "zsh".to_owned()]);
    }

    #[test]
    fn agent_roots_skip_children_of_the_same_agent_and_claimed_trees() {
        let table = ProcessTable::from_facts(
            vec![
                facts(1, None, "launchd", "/sbin/launchd", 1),
                facts(10, Some(1), "codex", "/usr/local/bin/codex", 10),
                facts(11, Some(10), "codex", "/usr/local/bin/codex", 11),
                facts(20, Some(1), "claude", "/bin/claude", 10),
                facts(21, Some(20), "claude", "/bin/claude", 11),
                facts(30, Some(1), "gemini", "/usr/local/bin/gemini", 10),
                facts(999, Some(1), "yardmaster", "/bin/yardmaster", 10),
            ],
            999,
        );
        let roots = agent_roots(&table, &BTreeSet::from([20]));
        let pids: Vec<u32> = roots.iter().map(|(p, _)| *p).collect();
        assert_eq!(pids, vec![10, 30]);
    }

    #[test]
    fn stale_claude_session_files_are_ignored() {
        let dir = std::env::temp_dir().join(format!("yardmaster-live-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sessions")).unwrap();
        let write = |pid: u32, started_ms: u64| {
            let body = format!(
                r#"{{"pid":{pid},"sessionId":"s{pid}","cwd":"/work/app","startedAt":{started_ms},"name":"Fix it","status":"busy","statusUpdatedAt":5}}"#
            );
            std::fs::write(dir.join(format!("sessions/{pid}.json")), body).unwrap();
        };
        write(20, 20_000); // process started at 10 s, session at 20 s: live
        write(40, 1_000); // recycled pid: process started long after the session
        write(50, 20_000); // no such process
        let table = ProcessTable::from_facts(
            vec![
                facts(20, Some(1), "claude", "/bin/claude", 10),
                facts(40, Some(1), "claude", "/bin/claude", 5_000),
                facts(999, Some(1), "yardmaster", "/bin/yardmaster", 1),
            ],
            999,
        );
        let live = claude_sessions(&dir, &table);
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].pid, 20);
        assert_eq!(live[0].status, LiveStatus::Working);
        assert_eq!(live[0].title.as_deref(), Some("Fix it"));
        assert_eq!(live[0].status_since_ms, Some(5));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn find_claude_transcript_rejects_path_traversal() {
        let dir = std::env::temp_dir().join(format!("yardmaster-live-trav-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("projects/demo")).unwrap();
        std::fs::write(dir.join("projects/secret.jsonl"), "{}\n").unwrap();
        std::fs::write(dir.join("projects/demo/ok-id.jsonl"), "{}\n").unwrap();
        assert_eq!(
            find_claude_transcript(&dir, "ok-id"),
            Some(dir.join("projects/demo/ok-id.jsonl"))
        );
        for bad in ["../secret", "demo/ok-id", "..", ".", "a\\b"] {
            assert_eq!(find_claude_transcript(&dir, bad), None, "{bad}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn read_meta_handles_multibyte_utf8_past_one_mib() {
        let dir = std::env::temp_dir().join(format!("yardmaster-live-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("rollout.jsonl");
        let line1 = r#"{"type":"session_meta","payload":{"id":"t1","cwd":"/work"}}"#;
        let mut bytes = Vec::with_capacity(1024 * 1024 + 64);
        bytes.extend_from_slice(line1.as_bytes());
        bytes.push(b'\n');
        // Pad so a 4-byte emoji straddles the 1 MiB boundary on line 2.
        let pad = 1024 * 1024 - bytes.len() - 2;
        bytes.resize(bytes.len() + pad, b'a');
        bytes.extend_from_slice("🦀".as_bytes());
        bytes.push(b'\n');
        std::fs::write(&file, &bytes).unwrap();
        let meta = read_meta(&file).unwrap();
        assert_eq!(meta.id.as_deref(), Some("t1"));
        assert_eq!(meta.cwd.as_deref(), Some("/work"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
