//! Reclaim: the one path that removes agent data from vendor directories.
//!
//! Two steps, enforced by the types. [`plan_prune`] is the dry run: it picks items,
//! refuses the ones that must not be touched, and returns a [`PrunePlan`] that can only
//! be built here. [`prune_safely`] accepts nothing but such a plan, checks every item
//! again against a fresh live scan just before it moves, and *moves* the item's files
//! into the system Trash through [`yardmaster_space::trash`] (the only mover), which
//! records them so the app can put them back. Nothing is hard-deleted from a vendor
//! directory.
//!
//! Batches pruned before the Trash went into the app-owned [`Archive`]; it is still
//! listed, restorable, and purgeable. [`Archive::purge`] is the only hard delete in the
//! crate, and works inside the archive and nowhere else.
//!
//! Three groups of items go this one way ([`Scope`]): sessions (transcripts and their
//! per-session files), caches (logs and temporary files agents leave behind, see
//! [`caches`](crate::caches)), and the git worktrees agents create (see
//! [`worktrees`](crate::worktrees)). Each [`ItemKind`] has one place it may live and one
//! path shape ([`shape_ok`]); anything else is refused.
//!
//! An item is refused when:
//!
//! - it is live: a running session of the same agent has its id (or the id of a
//!   subagent folded into it); a running session whose id is unknown protects that
//!   agent's sessions in its folder, or all of them when the folder is unknown too.
//!   Caches are live when a running session may still use them, worktrees when any
//!   running process works inside them;
//! - any of its files was written in the last [`RECENT_WRITE_MS`];
//! - a path is not shaped like data of its kind (never memory, settings, credentials,
//!   skills, plugins, or anything else), leaves its root, or is a link;
//! - a worktree has uncommitted changes or commits no branch or tag contains.
//!
//! Codex keeps a thread index in its own SQLite files; they are never touched, so a
//! pruned thread may stay listed there until Codex notices the rollout is gone.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use yardmaster_core::Agent;

use yardmaster_core::ProcessScanner;
use yardmaster_space::trash::Trash;

use crate::claude::{is_plain_name, SESSION_DATA};
use crate::fsutil::{
    tree_bytes, tree_bytes_to, tree_modified_ms, tree_modified_ms_to, unique_temp_path,
};
use crate::live::{now_ms, LiveScan, LiveScanner};
use crate::model::Session;
use crate::{caches, paths, worktrees, Error, Result};

/// A session with a file written more recently than this is never pruned.
pub const RECENT_WRITE_MS: u64 = 10 * 60 * 1000;

/// File name of the manifest in every archive batch.
const MANIFEST: &str = "manifest.json";

/// Deepest directory level the cross-device copy descends to before giving up.
pub(crate) const COPY_DEPTH: usize = 64;

/// Path components that are never moved, wherever they appear below a vendor root.
const NEVER: [&str; 16] = [
    "memory",
    "memories",
    "CLAUDE.md",
    "AGENTS.md",
    "settings.json",
    "settings.local.json",
    ".credentials.json",
    "credentials.json",
    "auth.json",
    "config.toml",
    ".claude.json",
    "skills",
    "plugins",
    "commands",
    "hooks",
    "rules",
];

/// Vendor data directories a plan reads and a live scan checks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roots {
    /// Claude Code's directory (`~/.claude`).
    pub claude: Option<PathBuf>,
    /// Claude Code's cache folder ([`paths::claude_cache_root`]).
    pub claude_cache: Option<PathBuf>,
    /// Codex's directory (`~/.codex`).
    pub codex: Option<PathBuf>,
    /// Gemini CLI's directory (`~/.gemini`).
    pub gemini: Option<PathBuf>,
    /// Cursor's directory (`~/.cursor`).
    pub cursor: Option<PathBuf>,
    /// Pi's session directory (`~/.pi/agent/sessions`).
    pub pi: Option<PathBuf>,
    /// The Qwen Code folder holding `projects/` (`~/.qwen`).
    pub qwen: Option<PathBuf>,
}

impl Roots {
    /// The default locations, honouring `CLAUDE_CONFIG_DIR`, `CODEX_HOME`,
    /// `GEMINI_CLI_HOME`, `PI_CODING_AGENT_DIR`, `PI_CODING_AGENT_SESSION_DIR`,
    /// `QWEN_HOME`, and `QWEN_RUNTIME_DIR`.
    #[must_use]
    pub fn default_locations() -> Self {
        Self {
            claude: paths::claude_root(),
            claude_cache: paths::claude_cache_root(),
            codex: paths::codex_root(),
            gemini: paths::gemini_root(),
            cursor: paths::cursor_root(),
            pi: paths::pi_sessions_root(),
            qwen: paths::qwen_runtime_root(),
        }
    }

    fn of(&self, agent: &Agent) -> Option<&Path> {
        match agent {
            Agent::ClaudeCode => self.claude.as_deref(),
            Agent::Codex => self.codex.as_deref(),
            Agent::GeminiCli => self.gemini.as_deref(),
            Agent::Cursor => self.cursor.as_deref(),
            Agent::Pi => self.pi.as_deref(),
            Agent::QwenCode => self.qwen.as_deref(),
            _ => None,
        }
    }

    /// Whether `root` is the one place items of `kind` may live.
    fn fits(&self, kind: ItemKind, agent: &Agent, root: &Path) -> bool {
        let is = |r: &Option<PathBuf>| r.as_deref() == Some(root);
        match kind {
            // Sessions take their root from `of` when planned; checked by shape.
            ItemKind::Session => true,
            ItemKind::DebugLog | ItemKind::ShellSnapshot => {
                *agent == Agent::ClaudeCode && is(&self.claude)
            }
            ItemKind::McpLogs => *agent == Agent::ClaudeCode && is(&self.claude_cache),
            ItemKind::TempClone | ItemKind::TempFile => *agent == Agent::Codex && is(&self.codex),
            ItemKind::Worktree => worktrees::is_container(agent, root, self),
        }
    }
}

/// What an item is. Each kind lives in one place and has one path shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    /// A session's transcript and per-session files.
    #[default]
    Session,
    /// A Claude Code debug log (`debug/<id>.txt`).
    DebugLog,
    /// The shell environment Claude Code captures when a session starts
    /// (`shell-snapshots/snapshot-*.sh`).
    ShellSnapshot,
    /// One MCP server's logs for one project, in Claude Code's cache folder.
    McpLogs,
    /// A temporary git clone Codex left in `.tmp/`.
    TempClone,
    /// The temporary file of an interrupted write in Codex's folder.
    TempFile,
    /// A git worktree an agent created.
    Worktree,
}

impl ItemKind {
    /// Which group of Reclaim the kind belongs to.
    #[must_use]
    pub fn group(self) -> Group {
        match self {
            Self::Session => Group::Sessions,
            Self::Worktree => Group::Worktrees,
            _ => Group::Caches,
        }
    }

    /// `session`, `debug log`, `MCP logs`, …
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::DebugLog => "debug log",
            Self::ShellSnapshot => "shell snapshot",
            Self::McpLogs => "MCP logs",
            Self::TempClone => "temporary clone",
            Self::TempFile => "temporary file",
            Self::Worktree => "worktree",
        }
    }

    /// Folder name inside an archive batch.
    fn slug(self) -> &'static str {
        match self {
            Self::Session => "sessions",
            Self::DebugLog => "debug-logs",
            Self::ShellSnapshot => "shell-snapshots",
            Self::McpLogs => "mcp-logs",
            Self::TempClone => "temp-clones",
            Self::TempFile => "temp-files",
            Self::Worktree => "worktrees",
        }
    }
}

/// The three things Reclaim cleans up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// Session transcripts and their per-session files.
    Sessions,
    /// Logs and temporary files agents leave behind.
    Caches,
    /// Git worktrees agents created.
    Worktrees,
}

impl Group {
    /// Every group, in display order.
    pub const ALL: [Self; 3] = [Self::Sessions, Self::Caches, Self::Worktrees];

    /// `1 session`, `12 leftovers`, `2 worktrees`.
    #[must_use]
    pub fn count_label(self, n: usize) -> String {
        let (one, many) = match self {
            Self::Sessions => ("session", "sessions"),
            Self::Caches => ("leftover", "leftovers"),
            Self::Worktrees => ("worktree", "worktrees"),
        };
        format!("{n} {}", if n == 1 { one } else { many })
    }
}

/// `3 sessions, 12 leftovers, and 1 worktree`: the non-empty groups among `kinds`, or
/// `nothing`.
#[must_use]
pub fn kinds_label(kinds: impl IntoIterator<Item = ItemKind>) -> String {
    let mut counts = [0usize; 3];
    for kind in kinds {
        let slot = Group::ALL
            .iter()
            .position(|g| *g == kind.group())
            .unwrap_or_default();
        counts[slot] += 1;
    }
    let parts: Vec<String> = Group::ALL
        .iter()
        .zip(counts)
        .filter(|(_, n)| *n > 0)
        .map(|(g, n)| g.count_label(n))
        .collect();
    match parts.as_slice() {
        [] => "nothing".to_owned(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// Which groups a [`Selection`] picks from. Nothing by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    /// Session transcripts and their per-session files.
    #[serde(default)]
    pub sessions: bool,
    /// Logs and temporary files.
    #[serde(default)]
    pub caches: bool,
    /// Agent-created git worktrees.
    #[serde(default)]
    pub worktrees: bool,
}

impl Scope {
    /// Sessions only.
    pub const SESSIONS: Self = Self {
        sessions: true,
        caches: false,
        worktrees: false,
    };

    /// Every group.
    pub const ALL: Self = Self {
        sessions: true,
        caches: true,
        worktrees: true,
    };

    /// Whether `group` is in scope.
    #[must_use]
    pub fn has(self, group: Group) -> bool {
        match group {
            Group::Sessions => self.sessions,
            Group::Caches => self.caches,
            Group::Worktrees => self.worktrees,
        }
    }
}

/// Which items to prune. Filters combine; a selection with neither `ids` nor
/// `older_than_ms`, or with an empty `scope`, picks nothing, so an empty filter never
/// means "everything". `ids` name sessions: a selection with ids picks nothing else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    /// Only these session ids (exact).
    #[serde(default)]
    pub ids: Vec<String>,
    /// Only items whose newest file is older than this.
    #[serde(default)]
    pub older_than_ms: Option<u64>,
    /// Only this agent's items.
    #[serde(default)]
    pub agent: Option<Agent>,
    /// Only items whose project folder is this folder or below it (caches have none).
    #[serde(default)]
    pub project: Option<PathBuf>,
    /// Which groups to pick from.
    #[serde(default)]
    pub scope: Scope,
}

impl Selection {
    fn picks(&self, c: &Candidate, now_ms: u64) -> bool {
        if !self.scope.has(c.kind.group()) {
            return false;
        }
        if self.ids.is_empty() && self.older_than_ms.is_none() {
            return false;
        }
        if !self.ids.is_empty() && (c.kind != ItemKind::Session || !self.ids.contains(&c.id)) {
            return false;
        }
        if let Some(age) = self.older_than_ms {
            // Unknown age is never old enough.
            let old = c
                .modified_ms
                .is_some_and(|m| now_ms.saturating_sub(m) > age);
            if !old {
                return false;
            }
        }
        if self.agent.as_ref().is_some_and(|a| *a != c.agent) {
            return false;
        }
        if let Some(project) = &self.project {
            if !c.cwd.as_deref().is_some_and(|d| d.starts_with(project)) {
                return false;
            }
        }
        true
    }
}

/// Something [`plan_prune`] may move, before it is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub kind: ItemKind,
    pub agent: Agent,
    /// Session id, or the item's name for caches and worktrees.
    pub id: String,
    pub title: Option<String>,
    /// The project folder, when known.
    pub cwd: Option<PathBuf>,
    pub modified_ms: Option<u64>,
    pub bytes: u64,
    /// The folder the paths live in; `None` when the agent has none.
    pub root: Option<PathBuf>,
    pub paths: Vec<PathBuf>,
}

impl Candidate {
    fn session(s: &Session, root: Option<&Path>) -> Self {
        Self {
            kind: ItemKind::Session,
            agent: s.agent.clone(),
            id: s.id.clone(),
            title: s.title.clone(),
            cwd: s.cwd.clone(),
            modified_ms: s.modified_ms,
            bytes: s.bytes,
            root: root.map(Path::to_path_buf),
            paths: s.paths.clone(),
        }
    }

    fn target(&self) -> Target<'_> {
        Target {
            kind: self.kind,
            agent: &self.agent,
            id: &self.id,
            cwd: self.cwd.as_deref(),
            root: self.root.as_deref(),
            paths: &self.paths,
        }
    }
}

/// What [`vet`] checks, borrowed from a candidate or a planned item.
struct Target<'a> {
    kind: ItemKind,
    agent: &'a Agent,
    id: &'a str,
    cwd: Option<&'a Path>,
    root: Option<&'a Path>,
    paths: &'a [PathBuf],
}

/// Why an item is left where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PruneRefusal {
    /// A running session of the same agent owns it (or might).
    Live,
    /// A file of the session was written within [`RECENT_WRITE_MS`].
    RecentlyWritten {
        /// The newest modification time, milliseconds since the Unix epoch.
        modified_ms: u64,
    },
    /// A path is not session data of this vendor, or leaves its directory.
    NotSessionData {
        /// The offending path.
        path: PathBuf,
    },
    /// A path is a symbolic link.
    Link {
        /// The offending path.
        path: PathBuf,
    },
    /// The transcript is no longer there.
    Gone,
    /// No data directory is known for this agent.
    UnsupportedAgent,
    /// A running process works inside the worktree.
    InUse {
        /// Process id.
        pid: u32,
        /// Process name.
        name: String,
    },
    /// The worktree has uncommitted or untracked changes.
    Uncommitted,
    /// The worktree's detached `HEAD` holds commits no branch or tag contains.
    CommitsOnNoBranch,
    /// git could not be asked about the worktree.
    GitFailed {
        /// What went wrong.
        message: String,
    },
}

impl PruneRefusal {
    /// One short phrase for lists: `running now`, `written 3 minutes ago`, …
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::Live => "running now",
            Self::RecentlyWritten { .. } => "written in the last 10 minutes",
            Self::NotSessionData { .. } => "not agent data",
            Self::Link { .. } => "a link",
            Self::Gone => "already gone",
            Self::UnsupportedAgent => "agent not supported",
            Self::InUse { .. } => "in use by a running process",
            Self::Uncommitted => "uncommitted changes",
            Self::CommitsOnNoBranch => "commits on no branch",
            Self::GitFailed { .. } => "git could not check it",
        }
    }
}

/// One item the plan will move, as it was when planned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PruneItem {
    /// What it is.
    pub kind: ItemKind,
    /// Which agent wrote it.
    pub agent: Agent,
    /// Vendor session id; for caches and worktrees, the item's name.
    pub session_id: String,
    /// Session title (a description for caches, the branch for worktrees).
    pub title: Option<String>,
    /// Working directory (the main checkout for worktrees), when known.
    pub cwd: Option<PathBuf>,
    /// Newest file, milliseconds since the Unix epoch.
    pub modified_ms: Option<u64>,
    /// Bytes on disk.
    pub bytes: u64,
    /// The folder the paths live in (vendor directory, cache folder, worktree folder).
    pub root: PathBuf,
    /// Files and directories to move, transcript first.
    pub paths: Vec<PathBuf>,
    /// Worktrees only: whether it is finished (its `HEAD` is already in the main line
    /// and no stash was made on its branch). An unfinished one still moves only when
    /// nothing would be lost, but the user should look first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<bool>,
}

/// An item left in place, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refused {
    /// What it is.
    pub kind: ItemKind,
    /// Which agent wrote it.
    pub agent: Agent,
    /// Vendor session id; for caches and worktrees, the item's name.
    pub session_id: String,
    /// Session title, when recorded.
    pub title: Option<String>,
    /// Working directory, when recorded.
    pub cwd: Option<PathBuf>,
    /// Bytes on disk.
    pub bytes: u64,
    /// Why it stays.
    pub reason: PruneRefusal,
}

/// The dry run. Built only by [`plan_prune`]; executed only by [`prune_safely`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PrunePlan {
    items: Vec<PruneItem>,
    refused: Vec<Refused>,
    bytes: u64,
    planned_at_ms: u64,
    #[serde(skip)]
    roots: Roots,
}

impl PrunePlan {
    /// Sessions that will be moved to the archive.
    #[must_use]
    pub fn items(&self) -> &[PruneItem] {
        &self.items
    }

    /// Sessions the selection picked that stay where they are.
    #[must_use]
    pub fn refused(&self) -> &[Refused] {
        &self.refused
    }

    /// Bytes the items occupy.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// When the plan was made, milliseconds since the Unix epoch.
    #[must_use]
    pub fn planned_at_ms(&self) -> u64 {
        self.planned_at_ms
    }

    /// Nothing to move.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Items of `group` that will move.
    #[must_use]
    pub fn count(&self, group: Group) -> usize {
        self.items
            .iter()
            .filter(|i| i.kind.group() == group)
            .count()
    }
}

/// One item moved to the Trash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pruned {
    /// What it is.
    pub kind: ItemKind,
    /// Which agent wrote it.
    pub agent: Agent,
    /// Vendor session id; for caches and worktrees, the item's name.
    pub session_id: String,
    /// Session title, when recorded.
    pub title: Option<String>,
    /// Bytes moved.
    pub bytes: u64,
}

/// One item that could not be moved; whatever was moved went back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PruneFailure {
    /// What it is.
    pub kind: ItemKind,
    /// Which agent wrote it.
    pub agent: Agent,
    /// Vendor session id; for caches and worktrees, the item's name.
    pub session_id: String,
    /// Session title, when recorded.
    pub title: Option<String>,
    /// What went wrong.
    pub error: String,
}

/// What [`prune_safely`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PruneReport {
    /// The Trash batch the items went to, when any did.
    pub batch: Option<String>,
    /// Items now in the Trash.
    pub moved: Vec<Pruned>,
    /// Items refused when checked again just before moving.
    pub refused: Vec<Refused>,
    /// Items that could not be moved.
    pub failed: Vec<PruneFailure>,
    /// Bytes moved.
    pub bytes: u64,
}

/// The dry run: pick items with `selection`, refuse what must stay, and return the
/// plan. `sessions` come from a scan; caches and worktrees are found here when the
/// scope asks for them. Reads the file system, runs one live scan (and asks git about
/// worktrees, read-only); changes nothing.
#[must_use]
pub fn plan_prune(roots: &Roots, sessions: &[Session], selection: &Selection) -> PrunePlan {
    let guard = Guard::scan(roots, selection.scope.worktrees);
    let picks_extras = selection.ids.is_empty() && selection.older_than_ms.is_some();
    let mut extras = Vec::new();
    if picks_extras && selection.scope.caches {
        extras.extend(caches::find(roots, sessions));
    }
    if picks_extras && selection.scope.worktrees {
        extras.extend(worktrees::find(roots, sessions));
    }
    build_plan(roots, sessions, extras, selection, &guard)
}

/// Move every item of `plan` to `trash`, after checking each one again against a fresh
/// live scan. An item moves completely or not at all.
#[must_use]
pub fn prune_safely(plan: &PrunePlan, trash: &Trash) -> PruneReport {
    let worktrees = plan.count(Group::Worktrees) > 0;
    let guard = Guard::scan(&plan.roots, worktrees);
    execute(plan, trash, &guard)
}

/// What is running now, as far as pruning is concerned.
#[derive(Debug, Clone, Default)]
struct Guard {
    /// `(agent, session id)` of running sessions.
    ids: HashSet<(Agent, String)>,
    /// Running sessions whose id is unknown: agent and folder.
    unknown: Vec<(Agent, Option<PathBuf>)>,
    /// Running Claude Code sessions: start (ms) and folder, each `None` when unknown.
    claude: Vec<(Option<u64>, Option<PathBuf>)>,
    /// Running processes with a known working folder: pid, name, folder.
    busy: Vec<(u32, String, PathBuf)>,
    roots: Roots,
    now_ms: u64,
}

impl Guard {
    /// One live scan; with `processes`, also every process's working folder (worktrees).
    fn scan(roots: &Roots, processes: bool) -> Self {
        // Qwen Code registers live sessions under its home, wherever its transcripts go.
        let live = LiveScanner::with_roots(roots.claude.clone(), roots.codex.clone())
            .with_gemini_root(roots.gemini.clone())
            .with_root(&Agent::Cursor, roots.cursor.clone())
            .with_root(&Agent::Pi, roots.pi.clone())
            // Two different folders: the PID registry lives under Qwen's home
            // (`$QWEN_HOME`), its transcripts under the runtime root (`$QWEN_RUNTIME_DIR`,
            // which `roots.qwen` holds). Reading the registry from the runtime path made
            // a live but idle Qwen session look prunable when the two differ; the roots
            // given (tests pass temporary ones) still decide where transcripts are.
            .with_root(
                &Agent::QwenCode,
                paths::qwen_root().or_else(|| roots.qwen.clone()),
            )
            .with_qwen_runtime(roots.qwen.clone())
            .scan(None);
        let mut guard = Self::from_live(&live, now_ms());
        guard.roots = roots.clone();
        if processes {
            let table = ProcessScanner::new().all();
            let me = table.current_pid();
            for p in table.iter().filter(|p| p.pid != me) {
                if let Some(cwd) = &p.cwd {
                    guard.busy.push((p.pid, p.name.clone(), cwd.clone()));
                }
            }
        }
        guard
    }

    fn from_live(live: &LiveScan, now_ms: u64) -> Self {
        let mut guard = Self {
            now_ms,
            ..Self::default()
        };
        for s in &live.sessions {
            if let Some(cwd) = &s.cwd {
                guard.busy.push((s.pid, s.agent.label(), cwd.clone()));
            }
            if !matches!(
                s.agent,
                Agent::ClaudeCode
                    | Agent::Codex
                    | Agent::GeminiCli
                    | Agent::Cursor
                    | Agent::Pi
                    | Agent::QwenCode
            ) {
                continue;
            }
            if s.agent == Agent::ClaudeCode {
                guard.claude.push((s.started_at_ms, s.cwd.clone()));
            }
            match s.session_id.as_deref().filter(|id| !id.is_empty()) {
                Some(id) => {
                    guard.ids.insert((s.agent.clone(), id.to_owned()));
                }
                None => guard.unknown.push((s.agent.clone(), s.cwd.clone())),
            }
        }
        guard
    }

    /// Why `t` is in use right now, if it is.
    fn in_use(&self, t: &Target<'_>) -> Option<PruneRefusal> {
        let live = match t.kind {
            ItemKind::Session => self.is_live(t.agent, t.id, t.cwd, t.paths),
            ItemKind::DebugLog => {
                self.ids.contains(&(Agent::ClaudeCode, t.id.to_owned()))
                    || self.unknown.iter().any(|(a, _)| *a == Agent::ClaudeCode)
            }
            ItemKind::ShellSnapshot => caches::snapshot_in_use(t.id, &self.claude),
            ItemKind::McpLogs => caches::mcp_logs_in_use(t.id, &self.claude),
            ItemKind::TempClone | ItemKind::TempFile => false,
            ItemKind::Worktree => {
                return t
                    .paths
                    .first()
                    .and_then(|p| worktrees::user(p, &self.busy))
                    .map(|(pid, name)| PruneRefusal::InUse { pid, name });
            }
        };
        live.then_some(PruneRefusal::Live)
    }

    fn is_live(&self, agent: &Agent, id: &str, cwd: Option<&Path>, paths: &[PathBuf]) -> bool {
        let by_id = self.ids.iter().any(|(a, live)| {
            a == agent
                && (live == id
                    || paths.iter().any(|p| {
                        p.file_name()
                            .is_some_and(|n| n.to_string_lossy().contains(live.as_str()))
                    }))
        });
        by_id
            || self
                .unknown
                .iter()
                .any(|(a, folder)| a == agent && (folder.is_none() || folder.as_deref() == cwd))
    }

    fn is_recent(&self, modified_ms: u64) -> bool {
        modified_ms.saturating_add(RECENT_WRITE_MS) > self.now_ms
    }
}

fn build_plan(
    roots: &Roots,
    sessions: &[Session],
    extras: Vec<Candidate>,
    selection: &Selection,
    guard: &Guard,
) -> PrunePlan {
    let mut plan = PrunePlan {
        items: Vec::new(),
        refused: Vec::new(),
        bytes: 0,
        planned_at_ms: guard.now_ms,
        roots: roots.clone(),
    };
    // A session kept inside a database (OpenCode) shares that file with every other
    // session: there is nothing of its own to move, so it is not a candidate at all.
    let picked: Vec<Candidate> = sessions
        .iter()
        .filter(|s| s.store.is_none())
        .map(|s| Candidate::session(s, roots.of(&s.agent)))
        .filter(|c| selection.picks(c, guard.now_ms))
        .collect();
    // A session's debug log is part of the session; never plan it twice.
    let taken: HashSet<&PathBuf> = picked.iter().flat_map(|c| &c.paths).collect();
    let extras: Vec<Candidate> = extras
        .into_iter()
        .filter(|c| selection.picks(c, guard.now_ms))
        .filter(|c| !c.paths.iter().any(|p| taken.contains(p)))
        .collect();
    for c in picked.iter().chain(&extras) {
        match vet(&c.target(), guard) {
            Ok(paths) => {
                plan.bytes = plan.bytes.saturating_add(c.bytes);
                let finished = (c.kind == ItemKind::Worktree)
                    .then(|| paths.iter().all(|p| worktrees::is_finished(&c.agent, p)));
                plan.items.push(PruneItem {
                    kind: c.kind,
                    agent: c.agent.clone(),
                    session_id: c.id.clone(),
                    title: c.title.clone(),
                    cwd: c.cwd.clone(),
                    modified_ms: c.modified_ms,
                    bytes: c.bytes,
                    root: c.root.clone().unwrap_or_default(),
                    paths,
                    finished,
                });
            }
            Err(reason) => plan.refused.push(Refused {
                kind: c.kind,
                agent: c.agent.clone(),
                session_id: c.id.clone(),
                title: c.title.clone(),
                cwd: c.cwd.clone(),
                bytes: c.bytes,
                reason,
            }),
        }
    }
    plan
}

/// Every check an item must pass, at planning time and again before moving. Returns
/// the paths that exist (a session's transcript must; the rest may have gone).
fn vet(t: &Target<'_>, guard: &Guard) -> std::result::Result<Vec<PathBuf>, PruneRefusal> {
    let Some(root) = t.root else {
        return Err(PruneRefusal::UnsupportedAgent);
    };
    if !guard.roots.fits(t.kind, t.agent, root) {
        return Err(PruneRefusal::NotSessionData {
            path: root.to_path_buf(),
        });
    }
    if let Some(reason) = guard.in_use(t) {
        return Err(reason);
    }
    let mut present = Vec::new();
    for (i, path) in t.paths.iter().enumerate() {
        match check_path(t.kind, t.agent, root, path, t.id) {
            Ok(()) => present.push(path.clone()),
            Err(PruneRefusal::Gone) if i > 0 || t.kind != ItemKind::Session => {}
            Err(reason) => return Err(reason),
        }
    }
    if present.is_empty() {
        return Err(PruneRefusal::Gone);
    }
    let newest = |p: &PathBuf| {
        if t.kind == ItemKind::Worktree {
            tree_modified_ms_to(p, COPY_DEPTH)
        } else {
            tree_modified_ms(p)
        }
    };
    if let Some(modified_ms) = present.iter().filter_map(newest).max() {
        if guard.is_recent(modified_ms) {
            return Err(PruneRefusal::RecentlyWritten { modified_ms });
        }
    }
    if t.kind == ItemKind::Worktree {
        for path in &present {
            worktrees::check_committed(t.agent, path)?;
        }
    }
    Ok(present)
}

/// A path may be moved when it has the shape of its kind, exists, is not a link, and
/// really lives under `root` once links in its parents are resolved.
fn check_path(
    kind: ItemKind,
    agent: &Agent,
    root: &Path,
    path: &Path,
    id: &str,
) -> std::result::Result<(), PruneRefusal> {
    let not_data = || PruneRefusal::NotSessionData {
        path: path.to_path_buf(),
    };
    let rel = path.strip_prefix(root).map_err(|_| not_data())?;
    if !shape_ok(kind, agent, rel, id) {
        return Err(not_data());
    }
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(PruneRefusal::Gone),
        Err(_) => return Err(not_data()),
    };
    if meta.file_type().is_symlink() {
        return Err(PruneRefusal::Link {
            path: path.to_path_buf(),
        });
    }
    let inside = match (fs::canonicalize(path), fs::canonicalize(root)) {
        (Ok(resolved), Ok(resolved_root)) => resolved.starts_with(resolved_root),
        _ => false,
    };
    if inside {
        Ok(())
    } else {
        Err(not_data())
    }
}

/// The path whitelist: whether `rel` (relative to the item's root) has the shape of
/// `kind`. Pure, so restore can apply the same rule to paths read from a manifest.
pub(crate) fn shape_ok(kind: ItemKind, agent: &Agent, rel: &Path, id: &str) -> bool {
    let Some(parts) = plain_parts(rel) else {
        return false;
    };
    match kind {
        ItemKind::Session => is_session_shape(agent, &parts, id),
        ItemKind::Worktree => worktrees::is_shape(&parts, id),
        _ => caches::agent_of(kind).as_ref() == Some(agent) && caches::is_shape(kind, &parts, id),
    }
}

/// The components of a relative path, when every one is a plain UTF-8 name that is
/// never in [`NEVER`].
fn plain_parts(rel: &Path) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    for component in rel.components() {
        match component {
            Component::Normal(part) => match part.to_str() {
                Some(s) if !NEVER.contains(&s) => parts.push(s),
                _ => return None,
            },
            _ => return None,
        }
    }
    (!parts.is_empty()).then_some(parts)
}

/// The places vendors keep per-session data, relative to their root.
fn is_session_shape(agent: &Agent, parts: &[&str], id: &str) -> bool {
    match agent {
        Agent::ClaudeCode => {
            if !is_plain_name(id) {
                return false;
            }
            let transcript = format!("{id}.jsonl");
            match parts {
                ["projects", dir, name] => {
                    is_plain_name(dir) && (*name == transcript || *name == id)
                }
                [dir, name] => SESSION_DATA
                    .iter()
                    .filter_map(|p| p.split_once('/'))
                    .any(|(d, n)| d == *dir && n.replace("{}", id) == *name),
                _ => false,
            }
        }
        Agent::Codex => match parts {
            [top, middle @ .., name] if *top == "sessions" || *top == "archived_sessions" => {
                let max_dirs = if *top == "sessions" { 4 } else { 0 };
                middle.len() <= max_dirs
                    && middle.iter().all(|d| is_plain_name(d))
                    && name.starts_with("rollout-")
                    && Path::new(name).extension().is_some_and(|e| e == "jsonl")
                    && is_plain_name(name)
            }
            _ => false,
        },
        Agent::GeminiCli => is_gemini_session_shape(parts, id),
        // `projects/<slug>/agent-transcripts/<id>/<id>.jsonl` and its `subagents/`.
        Agent::Cursor => {
            crate::pi::is_safe_id(id)
                && match parts {
                    ["projects", slug, "agent-transcripts", dir, name] => {
                        is_plain_name(slug)
                            && *dir == id
                            && (*name == format!("{id}.jsonl") || *name == "subagents")
                    }
                    _ => false,
                }
        }
        // `--<folder>--/<time>_<id>.jsonl`.
        Agent::Pi => {
            crate::pi::is_safe_id(id)
                && match parts {
                    [dir, name] => {
                        is_plain_name(dir)
                            && dir.len() > 4
                            && dir.starts_with("--")
                            && dir.ends_with("--")
                            && is_plain_name(name)
                            && crate::pi::id_from_name(name) == Some(id)
                    }
                    _ => false,
                }
        }
        // `projects/<folder>/chats/<id>.jsonl` and `<id>.runtime.json`.
        Agent::QwenCode => {
            crate::qwen::is_safe_id(id)
                && match parts {
                    ["projects", folder, "chats", name] => {
                        is_plain_name(folder)
                            && (*name == format!("{id}.jsonl")
                                || *name == format!("{id}.runtime.json"))
                    }
                    _ => false,
                }
        }
        _ => false,
    }
}

/// Gemini CLI keeps a session in its project folder `tmp/<project>/`: the transcript
/// `chats/session-<time>-<first 8 of id>.jsonl` (older: `.json`), subagent transcripts in
/// `chats/<id>/`, and `logs/session-<id>.jsonl`, `tool-outputs/session-<id>/`, and
/// `<id>/`. The id must be one that can name a folder without meaning another one.
fn is_gemini_session_shape(parts: &[&str], id: &str) -> bool {
    if !crate::gemini::is_safe_id(id) {
        return false;
    }
    let Some(short) = id.get(..8) else {
        return false;
    };
    let transcript = |name: &str| {
        is_plain_name(name)
            && Path::new(name)
                .extension()
                .is_some_and(|e| e == "jsonl" || e == "json")
    };
    match parts {
        ["tmp", project, rest @ ..] if is_plain_name(project) => match rest {
            ["chats", name] => {
                name.starts_with("session-")
                    && transcript(name)
                    && Path::new(name)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.ends_with(&format!("-{short}")))
            }
            ["chats", dir, name] => *dir == id && transcript(name),
            ["logs", name] => *name == format!("session-{id}.jsonl"),
            ["tool-outputs", name] => *name == format!("session-{id}"),
            [name] => *name == id,
            _ => false,
        },
        _ => false,
    }
}

fn execute(plan: &PrunePlan, trash: &Trash, guard: &Guard) -> PruneReport {
    let mut report = PruneReport::default();
    let mut batch = trash.batch();
    for item in &plan.items {
        let target = Target {
            kind: item.kind,
            agent: &item.agent,
            id: &item.session_id,
            cwd: item.cwd.as_deref(),
            root: Some(item.root.as_path()).filter(|r| !r.as_os_str().is_empty()),
            paths: &item.paths,
        };
        let paths = match vet(&target, guard) {
            Ok(paths) => paths,
            Err(reason) => {
                report.refused.push(Refused {
                    kind: item.kind,
                    agent: item.agent.clone(),
                    session_id: item.session_id.clone(),
                    title: item.title.clone(),
                    cwd: item.cwd.clone(),
                    bytes: item.bytes,
                    reason,
                });
                continue;
            }
        };
        let sized: Vec<(PathBuf, u64)> = paths
            .into_iter()
            .map(|p| {
                let bytes = if item.kind == ItemKind::Worktree {
                    tree_bytes_to(&p, COPY_DEPTH)
                } else {
                    tree_bytes(&p)
                };
                (p, bytes)
            })
            .collect();
        let bytes = sized.iter().fold(0u64, |a, (_, b)| a.saturating_add(*b));
        let label = item.title.as_deref().unwrap_or(&item.session_id);
        match batch.move_item(&trash_what(item), label, &sized) {
            Ok(()) => {
                report.bytes = report.bytes.saturating_add(bytes);
                report.moved.push(Pruned {
                    kind: item.kind,
                    agent: item.agent.clone(),
                    session_id: item.session_id.clone(),
                    title: item.title.clone(),
                    bytes,
                });
            }
            Err(err) => report.failed.push(failure(item, err)),
        }
    }
    if !batch.is_empty() {
        report.batch = Some(batch.id().to_owned());
    }
    report
}

/// What an item is in the Trash journal: `agent-<agent>-<kind>`, e.g.
/// `agent-claude-code-sessions`.
fn trash_what(item: &PruneItem) -> String {
    format!("agent-{}-{}", agent_dir(&item.agent), item.kind.slug())
}

fn failure(item: &PruneItem, error: String) -> PruneFailure {
    PruneFailure {
        kind: item.kind,
        agent: item.agent.clone(),
        session_id: item.session_id.clone(),
        title: item.title.clone(),
        error,
    }
}

/// Move a file or directory to `dst`, which must not exist. A rename when both sides
/// share a file system, else copy, verify, then remove the source. Verified either
/// way: the source is gone and the destination holds the same number of bytes.
fn move_path(src: &Path, dst: &Path) -> io::Result<u64> {
    if fs::symlink_metadata(dst).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already exists", dst.display()),
        ));
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let before = tree_bytes_to(src, COPY_DEPTH);
    if fs::rename(src, dst).is_err() {
        copy_then_remove(src, dst)?;
    }
    let src_gone = matches!(
        fs::symlink_metadata(src),
        Err(err) if err.kind() == io::ErrorKind::NotFound
    );
    let after = tree_bytes_to(dst, COPY_DEPTH);
    if !src_gone || after != before {
        return Err(io::Error::other(format!(
            "verification failed ({before} bytes before, {after} after)"
        )));
    }
    Ok(before)
}

/// Copy `src` to `dst` (another file system), check the byte counts, then remove the
/// source. A partial copy is removed again; the source is untouched on any error.
fn copy_then_remove(src: &Path, dst: &Path) -> io::Result<()> {
    let copied = match copy_tree(src, dst, 0) {
        Ok(copied) => copied,
        Err(err) => {
            let _ = remove_tree(dst);
            return Err(err);
        }
    };
    let expected = count_bytes(src, 0)?;
    if copied != expected || count_bytes(dst, 0)? != expected {
        let _ = remove_tree(dst);
        return Err(io::Error::other("the copy does not match the source"));
    }
    remove_tree(src)
}

fn copy_tree(src: &Path, dst: &Path, depth: usize) -> io::Result<u64> {
    let meta = fs::symlink_metadata(src)?;
    let kind = meta.file_type();
    if kind.is_file() {
        return fs::copy(src, dst);
    }
    if !kind.is_dir() {
        return Err(io::Error::other(format!(
            "{} is a link or a special file",
            src.display()
        )));
    }
    if depth >= COPY_DEPTH {
        return Err(io::Error::other("directory nesting too deep"));
    }
    fs::create_dir(dst)?;
    let mut total = 0u64;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        total = total.saturating_add(copy_tree(
            &entry.path(),
            &dst.join(entry.file_name()),
            depth + 1,
        )?);
    }
    Ok(total)
}

fn count_bytes(path: &Path, depth: usize) -> io::Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_file() {
        return Ok(meta.len());
    }
    if !meta.is_dir() || depth >= COPY_DEPTH {
        return Ok(0);
    }
    let mut total = 0u64;
    for entry in fs::read_dir(path)? {
        total = total.saturating_add(count_bytes(&entry?.path(), depth + 1)?);
    }
    Ok(total)
}

fn remove_tree(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Directory name per agent inside a batch.
fn agent_dir(agent: &Agent) -> &'static str {
    match agent {
        Agent::ClaudeCode => "claude-code",
        Agent::Codex => "codex",
        Agent::GeminiCli => "gemini-cli",
        Agent::Cursor => "cursor",
        Agent::Pi => "pi",
        Agent::QwenCode => "qwen-code",
        _ => "other",
    }
}

/// The app-owned place pruned sessions go to, one directory per prune ("batch") with
/// a `manifest.json` that says where every file came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    root: PathBuf,
}

/// One prune, as recorded in its manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch {
    /// Directory name inside the archive (milliseconds since the Unix epoch).
    pub id: String,
    /// When the prune ran, milliseconds since the Unix epoch.
    pub created_at_ms: u64,
    /// Bytes in the batch.
    pub bytes: u64,
    /// Sessions in the batch.
    pub sessions: Vec<ArchivedSession>,
}

/// One item inside a batch (named for sessions, which were the only kind at first).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivedSession {
    /// What it is; manifests written before caches and worktrees mean a session.
    #[serde(default)]
    pub kind: ItemKind,
    /// Which agent wrote it.
    pub agent: Agent,
    /// Vendor session id; for caches and worktrees, the item's name.
    pub session_id: String,
    /// Session title, when recorded.
    pub title: Option<String>,
    /// Working directory, when recorded.
    pub cwd: Option<PathBuf>,
    /// Newest file when it was archived, milliseconds since the Unix epoch.
    pub modified_ms: Option<u64>,
    /// The folder the files came from.
    pub root: PathBuf,
    /// Folder inside the batch that holds the entries; older manifests leave it out
    /// (then the agent's folder).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store: Option<PathBuf>,
    /// Files and directories, relative to `root` (and to the store folder).
    pub entries: Vec<ArchivedPath>,
}

impl ArchivedSession {
    /// The store folder inside the batch, when it is a plain relative path.
    fn store_rel(&self) -> Option<PathBuf> {
        match &self.store {
            None => Some(PathBuf::from(agent_dir(&self.agent))),
            Some(store) => {
                let plain = store
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)));
                (plain && !store.as_os_str().is_empty()).then(|| store.clone())
            }
        }
    }
}

/// One file or directory inside a batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivedPath {
    /// Path relative to the vendor root.
    pub rel: PathBuf,
    /// Bytes.
    pub bytes: u64,
}

/// What [`Archive::restore`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RestoreReport {
    /// Sessions moved back.
    pub restored: Vec<String>,
    /// Sessions left in the archive, with the reason.
    pub skipped: Vec<(String, String)>,
    /// Bytes moved back.
    pub bytes: u64,
}

impl Archive {
    /// The archive at `root` (created on the first prune).
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `archive/` in the app's data directory ([`yardmaster_core::config::data_dir`]).
    #[must_use]
    pub fn default_location() -> Option<Self> {
        yardmaster_core::config::data_dir().map(|d| Self::at(d.join("archive")))
    }

    /// The archive directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Every batch, newest first, with `bytes` measured on disk. Directories without a
    /// readable manifest are skipped and named in the notes.
    #[must_use]
    pub fn batches(&self) -> (Vec<Batch>, Vec<String>) {
        let mut batches = Vec::new();
        let mut notes = Vec::new();
        let Ok(entries) = fs::read_dir(&self.root) else {
            return (batches, notes);
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_batch_id(&name) || !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            match self.read(&name) {
                Ok(mut batch) => {
                    batch.bytes = tree_bytes(&entry.path());
                    batches.push(batch);
                }
                Err(err) => notes.push(err.to_string()),
            }
        }
        batches.sort_by(|a, b| b.created_at_ms.cmp(&a.created_at_ms).then(b.id.cmp(&a.id)));
        (batches, notes)
    }

    /// Bytes the archive occupies.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        tree_bytes(&self.root)
    }

    /// Move a batch's sessions back where they came from. A session whose files exist
    /// again at the original place is left in the archive (nothing is overwritten), as
    /// is one whose recorded paths are not session data. The batch directory is removed
    /// once it is empty.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownBatch`] for an unknown id, [`Error::Manifest`] for an unreadable
    /// manifest, [`Error::Io`] when the updated manifest cannot be written.
    pub fn restore(&self, id: &str) -> Result<RestoreReport> {
        let mut batch = self.read(id)?;
        let dir = self.root.join(id);
        let mut report = RestoreReport::default();
        let mut remaining = Vec::new();
        for session in batch.sessions {
            match restore_session(&dir, &session) {
                Ok(bytes) => {
                    report.bytes = report.bytes.saturating_add(bytes);
                    report.restored.push(session.session_id.clone());
                }
                Err(reason) => {
                    report.skipped.push((session.session_id.clone(), reason));
                    remaining.push(session);
                }
            }
        }
        if remaining.is_empty() {
            fs::remove_dir_all(&dir).map_err(|source| Error::Io {
                path: dir.clone(),
                source,
            })?;
        } else {
            batch.sessions = remaining;
            write_manifest(&dir, &batch).map_err(|source| Error::Io {
                path: dir.join(MANIFEST),
                source,
            })?;
        }
        Ok(report)
    }

    /// Delete a batch for good. This is the only hard delete of agent data, and it only
    /// ever removes a batch directory inside the archive. Returns the bytes freed.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownBatch`] when `id` is not a batch in this archive (including any
    /// id that is not a plain batch name), [`Error::Io`] when removal fails or leaves
    /// something behind.
    pub fn purge(&self, id: &str) -> Result<u64> {
        let dir = self.batch_dir(id)?;
        let bytes = tree_bytes(&dir);
        fs::remove_dir_all(&dir).map_err(|source| Error::Io {
            path: dir.clone(),
            source,
        })?;
        if fs::symlink_metadata(&dir).is_ok() {
            return Err(Error::Io {
                path: dir,
                source: io::Error::other("still present after removal"),
            });
        }
        Ok(bytes)
    }

    /// A batch directory that exists, is not a link, and holds a manifest.
    fn batch_dir(&self, id: &str) -> Result<PathBuf> {
        let unknown = || Error::UnknownBatch(id.to_owned());
        if !is_batch_id(id) {
            return Err(unknown());
        }
        let dir = self.root.join(id);
        let is_dir = fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir());
        if !is_dir || !dir.join(MANIFEST).is_file() {
            return Err(unknown());
        }
        Ok(dir)
    }

    fn read(&self, id: &str) -> Result<Batch> {
        let path = self.batch_dir(id)?.join(MANIFEST);
        let bad = |message: String| Error::Manifest {
            path: path.clone(),
            message,
        };
        let text = fs::read_to_string(&path).map_err(|e| bad(e.to_string()))?;
        let batch: Batch = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
        if batch.id != id {
            return Err(bad(format!("names batch {:?}", batch.id)));
        }
        Ok(batch)
    }
}

/// Batch ids are digits with an optional `-n` suffix; anything else (`..`, separators)
/// never names a batch.
fn is_batch_id(id: &str) -> bool {
    let (ms, n) = id.split_once('-').unwrap_or((id, "0"));
    !ms.is_empty()
        && !n.is_empty()
        && ms.bytes().all(|b| b.is_ascii_digit())
        && n.bytes().all(|b| b.is_ascii_digit())
}

/// Move one item back. All or nothing: the targets must all be free first.
fn restore_session(dir: &Path, session: &ArchivedSession) -> std::result::Result<u64, String> {
    if !session.root.is_absolute()
        || session
            .root
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return Err("the recorded folder is not a plain absolute path".into());
    }
    // The recorded folder itself may be a symlink (a dotfiles-managed `~/.claude`, which
    // prune accepted); every component below it is checked for links and escapes.
    if session.kind == ItemKind::Worktree && !worktrees::looks_like_container(&session.root) {
        return Err("the recorded folder is not a worktree folder".into());
    }
    let Some(store) = session.store_rel() else {
        return Err("the recorded archive folder is not plain".into());
    };
    let canon_root = fs::canonicalize(&session.root).ok();
    let store = dir.join(store);
    let mut moves = Vec::new();
    for entry in &session.entries {
        if !shape_ok(
            session.kind,
            &session.agent,
            &entry.rel,
            &session.session_id,
        ) {
            return Err(format!("{} is not agent data", entry.rel.display()));
        }
        let from = store.join(&entry.rel);
        let to = session.root.join(&entry.rel);
        if fs::symlink_metadata(&from).is_err() {
            // Never archived (the prune stopped early); nothing to bring back.
            continue;
        }
        // Reject any existing symlink component between `session.root` and `to` (or
        // an existing ancestor whose canonical path escapes `session.root`).
        let mut cur = session.root.clone();
        for comp in entry.rel.components() {
            cur.push(comp);
            match fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(format!("{} passes through a symlink", to.display()));
                    }
                    if let Some(ref root_canon) = canon_root {
                        let escaped =
                            fs::canonicalize(&cur).is_ok_and(|c| !c.starts_with(root_canon));
                        if escaped {
                            return Err(format!("{} leaves its recorded folder", to.display()));
                        }
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => break,
                Err(_) => return Err(format!("cannot inspect {}", cur.display())),
            }
        }
        if fs::symlink_metadata(&to).is_ok() {
            return Err(format!("{} exists again", to.display()));
        }
        moves.push((from, to));
    }
    if moves.is_empty() {
        return Err("nothing of it is in the archive".into());
    }
    let mut done: Vec<(&Path, &Path, u64)> = Vec::new();
    for (from, to) in &moves {
        match move_path(from, to) {
            Ok(bytes) => done.push((from, to, bytes)),
            Err(err) => {
                for (back_to, back_from, _) in done.iter().rev() {
                    let _ = move_path(back_from, back_to);
                }
                return Err(format!("{}: {err}", to.display()));
            }
        }
    }
    Ok(done.iter().fold(0u64, |a, (_, _, b)| a.saturating_add(*b)))
}

/// Write the manifest atomically (unique temp file, sync, then rename).
fn write_manifest(dir: &Path, batch: &Batch) -> io::Result<()> {
    use std::io::Write;
    let json = serde_json::to_vec_pretty(batch).map_err(io::Error::other)?;
    let tmp = unique_temp_path(dir, MANIFEST);
    let write_res = (|| -> io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(&json)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, dir.join(MANIFEST)) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClaudeCode, Codex, Vendor};
    use yardmaster_space::{Env as SpaceEnv, Os};

    const ID: &str = "11111111-1111-4111-8111-111111111111";
    const HOUR: u64 = 60 * 60 * 1000;

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "yardmaster-prune-{name}-{}-{}",
                std::process::id(),
                now_ms()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn copy_dir(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    /// A guard with no live sessions, an hour from now so fresh files look old.
    fn later() -> Guard {
        Guard {
            now_ms: now_ms() + HOUR,
            ..Guard::default()
        }
    }

    /// A Trash inside `dir` (the macOS layout, which only renames, so it runs on every
    /// OS), with its journal beside it.
    fn trash_in(dir: &Path) -> Trash {
        Trash::new(
            &SpaceEnv::new(dir.join("home"), Os::Mac, &[]),
            dir.join("state"),
        )
    }

    /// Writes an archive batch the way prune did before the Trash: every item of `plan`
    /// moved under the batch with a manifest. Restore and purge of such batches stay.
    fn legacy_archive(plan: &PrunePlan, archive: &Archive) -> String {
        let id = now_ms().to_string();
        let dir = archive.root().join(&id);
        fs::create_dir_all(&dir).unwrap();
        let mut batch = Batch {
            id: id.clone(),
            created_at_ms: now_ms(),
            bytes: 0,
            sessions: Vec::new(),
        };
        for item in plan.items() {
            let store = PathBuf::from(agent_dir(&item.agent));
            let mut entries = Vec::new();
            for p in &item.paths {
                let rel = p.strip_prefix(&item.root).unwrap().to_path_buf();
                let bytes = move_path(p, &dir.join(&store).join(&rel)).unwrap();
                batch.bytes += bytes;
                entries.push(ArchivedPath { rel, bytes });
            }
            batch.sessions.push(ArchivedSession {
                kind: item.kind,
                store: Some(store),
                agent: item.agent.clone(),
                session_id: item.session_id.clone(),
                title: item.title.clone(),
                cwd: item.cwd.clone(),
                modified_ms: item.modified_ms,
                root: item.root.clone(),
                entries,
            });
        }
        write_manifest(&dir, &batch).unwrap();
        id
    }

    fn all() -> Selection {
        Selection {
            older_than_ms: Some(0),
            scope: Scope::SESSIONS,
            ..Selection::default()
        }
    }

    #[test]
    fn only_session_data_has_the_right_shape() {
        let claude =
            |rel: &str| shape_ok(ItemKind::Session, &Agent::ClaudeCode, Path::new(rel), ID);
        assert!(claude(&format!("projects/-tmp-demo/{ID}.jsonl")));
        assert!(claude(&format!("projects/-tmp-demo/{ID}")));
        assert!(claude(&format!("file-history/{ID}")));
        assert!(claude(&format!("session-env/{ID}")));
        assert!(claude(&format!("debug/{ID}.txt")));
        assert!(!claude("projects/-tmp-demo/memory"));
        assert!(!claude("projects/-tmp-demo/memory/MEMORY.md"));
        assert!(!claude("settings.json"));
        assert!(!claude(".credentials.json"));
        assert!(!claude("projects/-tmp-demo/22222222.jsonl"), "another id");
        assert!(!claude(&format!("projects/../{ID}.jsonl")));
        assert!(!claude(&format!("projects/-tmp-demo/{ID}/subagents")));
        assert!(!claude(&format!("debug/{ID}")));
        assert!(!claude(&format!("plugins/{ID}")));
        assert!(!shape_ok(
            ItemKind::Session,
            &Agent::ClaudeCode,
            Path::new("projects/x/...jsonl"),
            ".."
        ));

        let codex = |rel: &str| shape_ok(ItemKind::Session, &Agent::Codex, Path::new(rel), "any");
        assert!(codex(
            "sessions/2026/09/30/rollout-2026-09-30T10-00-00-a.jsonl"
        ));
        assert!(codex("archived_sessions/rollout-2025-09-06-d.jsonl"));
        assert!(!codex("archived_sessions/2025/rollout-x.jsonl"));
        assert!(!codex("sessions/2026/09/30/notes.jsonl"));
        assert!(!codex("auth.json"));
        assert!(!codex("sqlite/state_5.sqlite"));
        assert!(!codex("memories/rollout-x.jsonl"));
        let id = "22222222-aaaa-4bbb-8ccc-dddddddddddd";
        let gemini = |rel: &str, id: &str| {
            shape_ok(ItemKind::Session, &Agent::GeminiCli, Path::new(rel), id)
        };
        assert!(gemini(
            "tmp/app/chats/session-2026-10-30T09-00-22222222.jsonl",
            id
        ));
        assert!(gemini(
            "tmp/app/chats/session-2025-08-01T10-00-22222222.json",
            id
        ));
        assert!(gemini(&format!("tmp/app/chats/{id}/x7k2pq9m.jsonl"), id));
        assert!(gemini(&format!("tmp/app/logs/session-{id}.jsonl"), id));
        assert!(gemini(&format!("tmp/app/tool-outputs/session-{id}"), id));
        assert!(gemini(&format!("tmp/app/{id}"), id));
        assert!(
            !gemini("tmp/app/chats/session-2026-10-30T09-00-33333333.jsonl", id),
            "another session's transcript"
        );
        assert!(!gemini("tmp/app/chats/notes.jsonl", id));
        assert!(!gemini(&format!("tmp/app/chats/other/{id}.jsonl"), id));
        assert!(!gemini(&format!("tmp/app/logs/session-{id}.jsonl.bak"), id));
        assert!(!gemini("tmp/app/logs/logs.json", id));
        assert!(!gemini("tmp/app/memory", "memory"), "reserved and never");
        assert!(!gemini("tmp/app/checkpoints", "checkpoints"));
        assert!(!gemini("tmp/app/shell_history", "shell_history"));
        assert!(!gemini("tmp/app/.project_root", ".project_root"));
        assert!(!gemini("tmp/app/settings.json", "settings.json"));
        assert!(!gemini("settings.json", id));
        assert!(!gemini("projects.json", id));
        assert!(!gemini(&format!("history/app/{id}"), id));
        assert!(!gemini(&format!("tmp/{id}"), id), "a project folder itself");
        assert!(!gemini("tmp/app/chats/session-x-short.jsonl", "short"));
        assert!(!gemini("tmp/app/../x/chats/session-a-22222222.jsonl", id));
        assert!(!shape_ok(
            ItemKind::Session,
            &Agent::GeminiCli,
            Path::new("sessions/rollout-x.jsonl"),
            "x"
        ));
    }

    #[test]
    fn gemini_sessions_move_and_restore() {
        let tmp = Temp::new("gemini");
        let root = tmp.0.join(".gemini");
        copy_dir(&fixture("gemini"), &root);
        fs::write(root.join("settings.json"), "{}").unwrap();
        let sessions = crate::GeminiCli::at(&root).sessions().unwrap().sessions;
        assert_eq!(sessions.len(), 3);
        let roots = Roots {
            gemini: Some(root.clone()),
            ..Roots::default()
        };
        let plan = build_plan(&roots, &sessions, Vec::new(), &all(), &later());
        assert!(plan.refused().is_empty(), "{:?}", plan.refused());
        assert_eq!(plan.items().len(), 3);
        assert_eq!(plan.bytes(), sessions.iter().map(|s| s.bytes).sum::<u64>());

        let trash = trash_in(&tmp.0);
        let report = execute(&plan, &trash, &later());
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert_eq!(report.moved.len(), 3);

        let demo = root.join("tmp/gemini-demo");
        let id = "22222222-aaaa-4bbb-8ccc-dddddddddddd";
        assert!(!demo
            .join("chats/session-2026-10-30T09-00-22222222.jsonl")
            .exists());
        assert!(!demo.join(format!("chats/{id}/x7k2pq9m.jsonl")).exists());
        assert!(!demo.join(format!("logs/session-{id}.jsonl")).exists());
        assert!(!demo.join(format!("tool-outputs/session-{id}")).exists());
        assert!(!demo.join(id).exists());
        // What Gemini CLI keeps per project, and its settings, stay.
        assert!(demo.join(".project_root").is_file());
        assert!(root.join("projects.json").is_file());
        assert!(root.join("settings.json").is_file());
        let seen = crate::GeminiCli::at(&root).sessions().unwrap().sessions;
        assert!(seen.is_empty(), "{seen:?}");

        assert!(trash.bin().join(id).join("plan.md").is_file());
        let batch = trash.batches().0.remove(0);
        assert!(batch
            .items
            .iter()
            .all(|i| i.what == "agent-gemini-cli-sessions"));
        let restored = trash.restore(&batch.id, None).unwrap();
        assert_eq!(restored.restored.len(), 3);
        let back = crate::GeminiCli::at(&root).sessions().unwrap().sessions;
        assert_eq!(back.len(), 3);
        let s = back.iter().find(|s| s.id == id).unwrap();
        assert_eq!(s.subagents, 1);
        assert!(demo.join(id).join("plan.md").is_file());
    }

    #[test]
    fn cursor_pi_and_qwen_session_shapes() {
        let id = "44444444-aaaa-4bbb-8ccc-dddddddddddd";
        let cursor =
            |rel: &str, id: &str| shape_ok(ItemKind::Session, &Agent::Cursor, Path::new(rel), id);
        let dir = format!("projects/w-app/agent-transcripts/{id}");
        assert!(cursor(&format!("{dir}/{id}.jsonl"), id));
        assert!(cursor(&format!("{dir}/subagents"), id));
        assert!(!cursor(&format!("{dir}/other.jsonl"), id));
        assert!(
            !cursor(&format!("projects/w-app/agent-transcripts/{id}"), id),
            "the folder"
        );
        assert!(!cursor("projects/w-app/mcps/x.json", id));
        assert!(!cursor("ide_state.json", id));
        assert!(!cursor(
            &format!("projects/w-app/agent-transcripts/x/{id}.jsonl"),
            id
        ));
        assert!(!cursor("projects/w-app/agent-transcripts/../x.jsonl", ".."));

        let id = "77777777-aaaa-4bbb-8ccc-dddddddddddd";
        let pi = |rel: &str, id: &str| shape_ok(ItemKind::Session, &Agent::Pi, Path::new(rel), id);
        assert!(pi(
            &format!("--w-app--/2026-11-05T08-00-00-000Z_{id}.jsonl"),
            id
        ));
        assert!(!pi("--w-app--/2026_other-id-12345.jsonl", id));
        assert!(
            !pi(&format!("w-app/x_{id}.jsonl"), id),
            "not a folder of Pi's"
        );
        assert!(!pi(&format!("x_{id}.jsonl"), id));
        assert!(!pi("--w-app--/settings.json", "settings.json"));
        assert!(!pi(&format!("--w-app--/sub/x_{id}.jsonl"), id));

        let id = "88888888-aaaa-4bbb-8ccc-dddddddddddd";
        let qwen =
            |rel: &str, id: &str| shape_ok(ItemKind::Session, &Agent::QwenCode, Path::new(rel), id);
        assert!(qwen(&format!("projects/-w-app/chats/{id}.jsonl"), id));
        assert!(qwen(
            &format!("projects/-w-app/chats/{id}.runtime.json"),
            id
        ));
        assert!(!qwen(&format!("projects/-w-app/chats/{id}.json"), id));
        assert!(
            !qwen(&format!("sessions/{id}.json"), id),
            "the live registry"
        );
        assert!(!qwen("settings.json", id));
        assert!(!qwen(&format!("projects/-w-app/{id}.jsonl"), id));
        assert!(
            !qwen("projects/-w-app/chats/x.jsonl", "x"),
            "an id too short to be one"
        );
        assert!(!shape_ok(
            ItemKind::Session,
            &Agent::KimiCode,
            Path::new("sessions/wd_x/1/agents/main/wire.jsonl"),
            "1"
        ));
    }

    /// Plan, move to the Trash, and restore every session of one fixture vendor root.
    fn round_trip(agent: &Agent, roots: &Roots, root: &Path, scan: impl Fn() -> Vec<Session>) {
        let sessions = scan();
        assert!(
            !sessions.is_empty(),
            "{agent:?}: the scan found no sessions"
        );
        let plan = build_plan(roots, &sessions, Vec::new(), &all(), &later());
        assert!(plan.refused().is_empty(), "{agent:?}: {:?}", plan.refused());
        assert_eq!(plan.items().len(), sessions.len());
        let trash = trash_in(&root.with_extension("trash"));
        let report = execute(&plan, &trash, &later());
        assert!(report.failed.is_empty(), "{agent:?}: {:?}", report.failed);
        assert!(scan().is_empty(), "{agent:?}: nothing left to list");
        for s in &sessions {
            for p in &s.paths {
                assert!(!p.exists(), "{agent:?}: {} moved", p.display());
            }
        }
        let batch = trash.batches().0.remove(0);
        trash.restore(&batch.id, None).unwrap();
        let back = scan();
        assert_eq!(back.len(), sessions.len(), "{agent:?}: restored");
        assert_eq!(back[0].tokens, sessions[0].tokens);
    }

    #[test]
    fn cursor_pi_and_qwen_sessions_move_and_restore() {
        let tmp = Temp::new("more-agents");

        let cursor = tmp.0.join(".cursor");
        copy_dir(&fixture("cursor/dot-cursor"), &cursor);
        fs::write(cursor.join("ide_state.json"), "{}").unwrap();
        let roots = Roots {
            cursor: Some(cursor.clone()),
            ..Roots::default()
        };
        round_trip(&Agent::Cursor, &roots, &cursor, || {
            crate::Cursor::at(&cursor)
                .with_user_dir(None)
                .sessions()
                .unwrap()
                .sessions
        });
        assert!(cursor.join("ide_state.json").is_file());

        let pi = tmp.0.join("pi-sessions");
        copy_dir(&fixture("pi/sessions"), &pi);
        let roots = Roots {
            pi: Some(pi.clone()),
            ..Roots::default()
        };
        round_trip(&Agent::Pi, &roots, &pi, || {
            crate::Pi::at(&pi).sessions().unwrap().sessions
        });

        let qwen = tmp.0.join(".qwen");
        copy_dir(&fixture("qwen"), &qwen);
        fs::write(qwen.join("settings.json"), "{}").unwrap();
        let roots = Roots {
            qwen: Some(qwen.clone()),
            ..Roots::default()
        };
        round_trip(&Agent::QwenCode, &roots, &qwen, || {
            crate::QwenCode::at(&qwen).sessions().unwrap().sessions
        });
        assert!(qwen.join("settings.json").is_file());
    }

    #[test]
    fn kimi_and_antigravity_sessions_are_not_pruned() {
        let kimi = crate::KimiCode::at(fixture("kimi"))
            .sessions()
            .unwrap()
            .sessions;
        let roots = Roots::default();
        let plan = build_plan(&roots, &kimi, Vec::new(), &all(), &later());
        let seen = plan.items();
        assert!(seen.is_empty(), "{seen:?}");
        assert_eq!(plan.refused().len(), 1);
    }

    #[test]
    fn a_live_gemini_session_is_refused() {
        let tmp = Temp::new("gemini-live");
        let root = tmp.0.join(".gemini");
        copy_dir(&fixture("gemini"), &root);
        let sessions = crate::GeminiCli::at(&root).sessions().unwrap().sessions;
        let roots = Roots {
            gemini: Some(root.clone()),
            ..Roots::default()
        };
        let mut guard = later();
        guard.ids.insert((
            Agent::GeminiCli,
            "22222222-aaaa-4bbb-8ccc-dddddddddddd".into(),
        ));
        guard
            .unknown
            .push((Agent::GeminiCli, Some(PathBuf::from("/tmp/api-service"))));
        let plan = build_plan(&roots, &sessions, Vec::new(), &all(), &guard);
        assert_eq!(plan.items().len(), 1, "only the legacy session");
        assert_eq!(plan.refused().len(), 2);
        assert!(plan
            .refused()
            .iter()
            .all(|r| r.reason == PruneRefusal::Live));
    }

    #[test]
    fn selection_needs_ids_or_an_age() {
        let mut s = Session::new(Agent::Codex, "abc".into(), PathBuf::from("/x"));
        s.modified_ms = Some(1_000);
        s.cwd = Some(PathBuf::from("/work/app/sub"));
        let c = Candidate::session(&s, None);
        let now = 1_000 + 5 * HOUR;
        assert!(!Selection::default().picks(&c, now), "empty picks nothing");
        let old = |ms| Selection {
            older_than_ms: Some(ms),
            scope: Scope::SESSIONS,
            ..Selection::default()
        };
        assert!(old(HOUR).picks(&c, now));
        assert!(!old(6 * HOUR).picks(&c, now));
        assert!(
            !Selection {
                scope: Scope::default(),
                ..old(HOUR)
            }
            .picks(&c, now),
            "empty scope picks nothing"
        );
        let by_id = Selection {
            ids: vec!["abc".into()],
            scope: Scope::SESSIONS,
            ..Selection::default()
        };
        assert!(by_id.picks(&c, now));
        assert!(!Selection {
            ids: vec!["abd".into()],
            ..by_id.clone()
        }
        .picks(&c, now));
        assert!(Selection {
            project: Some(PathBuf::from("/work/app")),
            ..old(0)
        }
        .picks(&c, now));
        assert!(!Selection {
            project: Some(PathBuf::from("/work/other")),
            ..old(0)
        }
        .picks(&c, now));
        assert!(!Selection {
            agent: Some(Agent::ClaudeCode),
            ..old(0)
        }
        .picks(&c, now));
        s.modified_ms = None;
        assert!(
            !old(0).picks(&Candidate::session(&s, None), now),
            "unknown age is never old"
        );

        // Caches and worktrees: only by age, only in scope, never by session id.
        let cache = Candidate {
            kind: ItemKind::TempClone,
            id: "git-abc".into(),
            cwd: None,
            ..c.clone()
        };
        assert!(!old(0).picks(&cache, now), "sessions only");
        let caches = Selection {
            scope: Scope {
                caches: true,
                ..Scope::default()
            },
            ..old(0)
        };
        assert!(caches.picks(&cache, now));
        assert!(!caches.picks(&c, now));
        assert!(!Selection {
            ids: vec!["git-abc".into()],
            ..caches.clone()
        }
        .picks(&cache, now));
        assert!(
            !Selection {
                project: Some(PathBuf::from("/work")),
                ..caches
            }
            .picks(&cache, now),
            "caches have no project"
        );
    }

    #[test]
    fn plan_refuses_live_recent_and_linked_sessions() {
        let tmp = Temp::new("plan");
        let root = tmp.0.join("claude");
        copy_dir(&fixture("claude"), &root);
        let scan = ClaudeCode::at(&root).sessions().unwrap();
        let roots = Roots {
            claude: Some(root.clone()),
            ..Roots::default()
        };

        let plan = build_plan(&roots, &scan.sessions, Vec::new(), &all(), &later());
        assert_eq!(plan.items().len(), 2, "{:?}", plan.refused());
        assert_eq!(plan.bytes(), scan.bytes());

        // Files written within the window are refused. (`fs::copy` keeps mtimes on
        // some systems, so "now" is placed just after the oldest file.)
        let oldest = scan
            .sessions
            .iter()
            .flat_map(|s| s.paths.iter().filter_map(|p| tree_modified_ms(p)))
            .min()
            .unwrap();
        let now = Guard {
            now_ms: oldest + 60_000,
            ..Guard::default()
        };
        let plan = build_plan(&roots, &scan.sessions, Vec::new(), &all(), &now);
        assert!(plan.is_empty(), "{plan:?}");
        assert!(plan
            .refused()
            .iter()
            .all(|r| matches!(r.reason, PruneRefusal::RecentlyWritten { .. })));

        // A running session with that id, or an unknown one in the same folder.
        let mut live = later();
        live.ids.insert((Agent::ClaudeCode, ID.into()));
        let plan = build_plan(&roots, &scan.sessions, Vec::new(), &all(), &live);
        assert_eq!(plan.items().len(), 1);
        assert_eq!(plan.refused()[0].session_id, ID);
        assert_eq!(plan.refused()[0].reason, PruneRefusal::Live);
        let mut live = later();
        live.unknown
            .push((Agent::ClaudeCode, Some(PathBuf::from("/tmp/demo"))));
        let plan = build_plan(&roots, &scan.sessions, Vec::new(), &all(), &live);
        assert_eq!(plan.refused().len(), 1);
        let mut live = later();
        live.unknown.push((Agent::ClaudeCode, None));
        let found = build_plan(&roots, &scan.sessions, Vec::new(), &all(), &live);
        assert!(found.is_empty(), "{found:?}");
        // A path outside the vendor directory, however it got into the list.
        let mut forged = scan.sessions.clone();
        forged[0].paths.push(tmp.0.join("elsewhere.txt"));
        fs::write(tmp.0.join("elsewhere.txt"), b"x").unwrap();
        let plan = build_plan(&roots, &forged, Vec::new(), &all(), &later());
        assert!(plan
            .refused()
            .iter()
            .any(|r| matches!(r.reason, PruneRefusal::NotSessionData { .. })));
    }

    #[cfg(unix)]
    #[test]
    fn links_are_refused() {
        let tmp = Temp::new("link");
        let root = tmp.0.join("claude");
        let dir = root.join("projects/-tmp-x");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("{ID}.jsonl")), b"{}\n").unwrap();
        fs::create_dir_all(tmp.0.join("outside")).unwrap();
        std::os::unix::fs::symlink(tmp.0.join("outside"), dir.join(ID)).unwrap();
        let scan = ClaudeCode::at(&root).sessions().unwrap();
        let roots = Roots {
            claude: Some(root),
            ..Roots::default()
        };
        let plan = build_plan(&roots, &scan.sessions, Vec::new(), &all(), &later());
        assert!(plan.is_empty(), "{plan:?}");
        assert!(matches!(
            plan.refused()[0].reason,
            PruneRefusal::Link { .. }
        ));
    }

    fn claude_and_codex(tmp: &Temp) -> (PathBuf, PathBuf, Vec<Session>, Roots) {
        let claude = tmp.0.join("claude");
        let codex = tmp.0.join("codex");
        copy_dir(&fixture("claude"), &claude);
        copy_dir(&fixture("codex"), &codex);
        let mut sessions = ClaudeCode::at(&claude).sessions().unwrap().sessions;
        sessions.extend(Codex::at(&codex).sessions().unwrap().sessions);
        let roots = Roots {
            claude: Some(claude.clone()),
            codex: Some(codex.clone()),
            ..Roots::default()
        };
        (claude, codex, sessions, roots)
    }

    #[test]
    fn prune_moves_to_the_trash_and_restore_puts_everything_back() {
        let tmp = Temp::new("roundtrip");
        let (claude, codex, sessions, roots) = claude_and_codex(&tmp);
        let trash = trash_in(&tmp.0);
        let transcript = claude.join(format!("projects/-tmp-demo/{ID}.jsonl"));
        let original = fs::read(&transcript).unwrap();

        let plan = build_plan(&roots, &sessions, Vec::new(), &all(), &later());
        assert_eq!(plan.items().len(), sessions.len());
        let report = execute(&plan, &trash, &later());
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert!(report.refused.is_empty(), "{:?}", report.refused);
        assert_eq!(report.moved.len(), sessions.len());
        assert_eq!(report.bytes, plan.bytes());

        // Session data moved; memory, notes, and the index stayed.
        assert!(!transcript.exists());
        assert!(!claude.join(format!("file-history/{ID}")).exists());
        assert!(claude.join("projects/-tmp-demo/memory/MEMORY.md").is_file());
        assert!(codex.join("session_index.jsonl").is_file());
        assert!(codex.join("sessions/2026/09/30/notes.jsonl").is_file());
        assert_eq!(
            fs::read(trash.bin().join(format!("{ID}.jsonl"))).unwrap(),
            original
        );

        let (batches, notes) = trash.batches();
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(batches.len(), 1);
        let batch = &batches[0];
        assert_eq!(Some(&batch.id), report.batch.as_ref());
        assert_eq!(batch.items.len(), sessions.len());

        // Restore never overwrites: a session that came back stays in the Trash.
        fs::write(&transcript, b"new").unwrap();
        let restored = trash.restore(&batch.id, None).unwrap();
        assert_eq!(restored.failed.len(), 1);
        assert_eq!(restored.restored.len(), sessions.len() - 1);
        assert_eq!(fs::read(&transcript).unwrap(), b"new");

        fs::remove_file(&transcript).unwrap();
        let restored = trash.restore(&batch.id, None).unwrap();
        assert_eq!(restored.restored.len(), 1);
        assert_eq!(fs::read(&transcript).unwrap(), original);
        assert!(claude.join(format!("file-history/{ID}")).is_dir());
        assert_eq!(
            ClaudeCode::at(&claude).sessions().unwrap().sessions.len(),
            2
        );
    }

    #[test]
    fn batches_archived_before_the_trash_still_restore() {
        let tmp = Temp::new("legacy");
        let (claude, _codex, sessions, roots) = claude_and_codex(&tmp);
        let archive = Archive::at(tmp.0.join("archive"));
        let transcript = claude.join(format!("projects/-tmp-demo/{ID}.jsonl"));
        let original = fs::read(&transcript).unwrap();
        let plan = build_plan(&roots, &sessions, Vec::new(), &all(), &later());
        let id = legacy_archive(&plan, &archive);
        assert!(!transcript.exists());

        let (batches, notes) = archive.batches();
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(batches[0].sessions.len(), sessions.len());

        // Restore never overwrites: a session that came back stays archived.
        fs::write(&transcript, b"new").unwrap();
        let restored = archive.restore(&id).unwrap();
        assert_eq!(restored.skipped.len(), 1);
        assert_eq!(restored.skipped[0].0, ID);
        assert_eq!(restored.restored.len(), sessions.len() - 1);
        assert_eq!(fs::read(&transcript).unwrap(), b"new");

        fs::remove_file(&transcript).unwrap();
        let restored = archive.restore(&id).unwrap();
        assert_eq!(restored.restored, vec![ID.to_owned()]);
        assert_eq!(fs::read(&transcript).unwrap(), original);
        assert!(claude.join(format!("file-history/{ID}")).is_dir());
        assert!(archive.batches().0.is_empty(), "empty batch removed");
    }

    #[test]
    fn execute_checks_again_before_moving() {
        let tmp = Temp::new("recheck");
        let root = tmp.0.join("claude");
        copy_dir(&fixture("claude"), &root);
        let scan = ClaudeCode::at(&root).sessions().unwrap();
        let roots = Roots {
            claude: Some(root.clone()),
            ..Roots::default()
        };
        let plan = build_plan(&roots, &scan.sessions, Vec::new(), &all(), &later());
        assert_eq!(plan.items().len(), 2);

        // Between the dry run and the move, one session started running again.
        let mut live = later();
        live.ids.insert((Agent::ClaudeCode, ID.into()));
        let report = execute(&plan, &trash_in(&tmp.0), &live);
        assert_eq!(report.moved.len(), 1);
        assert_eq!(report.refused.len(), 1);
        assert_eq!(report.refused[0].reason, PruneRefusal::Live);
        assert!(root
            .join(format!("projects/-tmp-demo/{ID}.jsonl"))
            .is_file());
    }

    #[test]
    fn purge_only_removes_batches_inside_the_archive() {
        let tmp = Temp::new("purge");
        let archive = Archive::at(tmp.0.join("archive"));
        fs::create_dir_all(tmp.0.join("victim")).unwrap();
        for bad in ["", "..", "../victim", "1/2", "abc", "12-", "-1"] {
            assert!(
                matches!(archive.purge(bad), Err(Error::UnknownBatch(_))),
                "{bad:?}"
            );
        }
        // A batch-shaped directory without a manifest is not ours to delete.
        fs::create_dir_all(archive.root().join("123")).unwrap();
        assert!(archive.purge("123").is_err());
        assert!(archive.root().join("123").is_dir());

        let id = "456".to_owned();
        let dir = archive.root().join(&id);
        fs::create_dir_all(&dir).unwrap();
        write_manifest(
            &dir,
            &Batch {
                id: id.clone(),
                created_at_ms: 456,
                bytes: 0,
                sessions: Vec::new(),
            },
        )
        .unwrap();
        fs::write(dir.join("data"), b"12345").unwrap();
        assert!(archive.purge(&id).unwrap() >= 5);
        assert!(!dir.exists());
        assert!(tmp.0.join("victim").is_dir());
    }

    #[test]
    fn cross_device_copy_is_verified_and_removes_the_source() {
        let tmp = Temp::new("copy");
        let src = tmp.0.join("src");
        fs::create_dir_all(src.join("a/b")).unwrap();
        fs::write(src.join("a/b/f.txt"), b"hello").unwrap();
        fs::write(src.join("g.txt"), b"!").unwrap();
        let dst = tmp.0.join("dst");
        copy_then_remove(&src, &dst).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(dst.join("a/b/f.txt")).unwrap(), b"hello");
        assert_eq!(count_bytes(&dst, 0).unwrap(), 6);

        // An existing destination is never replaced.
        fs::write(tmp.0.join("x"), b"x").unwrap();
        let err = move_path(&tmp.0.join("x"), &dst).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert!(tmp.0.join("x").is_file());
    }

    /// [`later`], with the roots the plan uses (caches and worktrees check them).
    fn later_with(roots: &Roots) -> Guard {
        Guard {
            roots: roots.clone(),
            ..later()
        }
    }

    fn scope(caches: bool, worktrees: bool) -> Selection {
        Selection {
            scope: Scope {
                sessions: false,
                caches,
                worktrees,
            },
            ..all()
        }
    }

    #[test]
    fn caches_are_archived_and_restored() {
        let tmp = Temp::new("caches");
        let claude = tmp.0.join("claude");
        let cache = tmp.0.join("cache");
        let codex = tmp.0.join("codex");
        copy_dir(&fixture("claude"), &claude);
        fs::create_dir_all(claude.join("shell-snapshots")).unwrap();
        fs::write(claude.join("shell-snapshots/snapshot-zsh-1-a.sh"), b"env").unwrap();
        fs::write(claude.join("debug/orphan.txt"), b"log").unwrap();
        fs::create_dir_all(cache.join("-tmp-demo/mcp-logs-github")).unwrap();
        fs::write(cache.join("-tmp-demo/mcp-logs-github/1.jsonl"), b"{}").unwrap();
        fs::create_dir_all(codex.join(".tmp/git-Ab12/objects")).unwrap();
        fs::write(codex.join(".tmp/git-Ab12/HEAD"), b"ref").unwrap();
        fs::write(codex.join("..codex-global-state.json.tmp-1-ab"), b"{}").unwrap();
        fs::write(codex.join("auth.json"), b"{}").unwrap();
        let roots = Roots {
            claude: Some(claude.clone()),
            claude_cache: Some(cache.clone()),
            codex: Some(codex.clone()),
            gemini: None,
            ..Roots::default()
        };
        let sessions = ClaudeCode::at(&claude).sessions().unwrap().sessions;
        let guard = later_with(&roots);

        // With sessions in scope, a session's own debug log goes with the session.
        let extras = caches::find(&roots, &sessions);
        let everything = Selection {
            scope: Scope::ALL,
            ..all()
        };
        let plan = build_plan(&roots, &sessions, extras.clone(), &everything, &guard);
        let debug_logs: Vec<&PruneItem> = plan
            .items()
            .iter()
            .filter(|i| i.kind == ItemKind::DebugLog)
            .collect();
        assert_eq!(debug_logs.len(), 1, "only the orphan");
        assert_eq!(debug_logs[0].session_id, "orphan");

        let plan = build_plan(&roots, &sessions, extras, &scope(true, false), &guard);
        assert!(plan.refused().is_empty(), "{:?}", plan.refused());
        assert_eq!(plan.count(Group::Caches), plan.items().len());
        assert_eq!(plan.count(Group::Sessions), 0);
        let kinds: HashSet<ItemKind> = plan.items().iter().map(|i| i.kind).collect();
        assert_eq!(kinds.len(), 5, "{kinds:?}");

        // A running Claude Code session started just before the snapshot keeps it.
        let mut running = later_with(&roots);
        running
            .claude
            .push((Some(1), Some(PathBuf::from("/tmp/demo"))));
        let refused = build_plan(
            &roots,
            &sessions,
            caches::find(&roots, &sessions),
            &scope(true, false),
            &running,
        );
        let kept: HashSet<ItemKind> = refused.refused().iter().map(|r| r.kind).collect();
        assert!(kept.contains(&ItemKind::ShellSnapshot));
        assert!(kept.contains(&ItemKind::McpLogs), "same project");

        let trash = trash_in(&tmp.0);
        let report = execute(&plan, &trash, &guard);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert_eq!(report.moved.len(), plan.items().len());
        assert!(!codex.join(".tmp/git-Ab12").exists());
        assert!(!cache.join("-tmp-demo/mcp-logs-github/1.jsonl").exists());
        assert!(codex.join("auth.json").is_file());
        let batch = report.batch.unwrap();
        assert!(trash.bin().join("git-Ab12/HEAD").is_file());

        let restored = trash.restore(&batch, None).unwrap();
        assert!(restored.skipped.is_empty(), "{:?}", restored.skipped);
        assert_eq!(fs::read(codex.join(".tmp/git-Ab12/HEAD")).unwrap(), b"ref");
        assert!(cache.join("-tmp-demo/mcp-logs-github/1.jsonl").is_file());
        assert!(claude.join("shell-snapshots/snapshot-zsh-1-a.sh").is_file());
    }

    #[test]
    fn caches_must_live_in_their_root() {
        let tmp = Temp::new("cache-roots");
        let codex = tmp.0.join("codex");
        fs::create_dir_all(codex.join(".tmp/git-Ab12")).unwrap();
        let roots = Roots {
            codex: Some(codex.clone()),
            ..Roots::default()
        };
        let mut found = caches::find(&roots, &[]);
        assert_eq!(found.len(), 1);
        // Forged: the right shape under the wrong folder.
        found[0].root = Some(tmp.0.clone());
        let plan = build_plan(&roots, &[], found, &scope(true, false), &later_with(&roots));
        assert!(plan.is_empty(), "{plan:?}");
        assert!(matches!(
            plan.refused()[0].reason,
            PruneRefusal::NotSessionData { .. }
        ));
    }

    /// Run git quietly; false when it fails or is not installed.
    fn git(dir: &Path, args: &[&str]) -> bool {
        std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    #[test]
    fn worktrees_move_only_when_git_has_everything() {
        let tmp = Temp::new("worktree");
        let repo = tmp.0.join("app");
        fs::create_dir_all(&repo).unwrap();
        if !git(&repo, &["init", "-q"]) {
            eprintln!("git not available; skipped");
            return;
        }
        fs::write(repo.join("a.txt"), b"a").unwrap();
        assert!(git(&repo, &["add", "a.txt"]));
        assert!(git(&repo, &["commit", "-q", "-m", "a"]));
        let wt = repo.join(".claude/worktrees/feature");
        assert!(git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feature",
                wt.to_str().unwrap()
            ]
        ));
        // A full clone in the folder is not a worktree and is never offered.
        fs::create_dir_all(repo.join(".claude/worktrees/clone/.git")).unwrap();

        let mut session = Session::new(Agent::ClaudeCode, "s".into(), PathBuf::from("/x"));
        session.cwd = Some(repo.clone());
        let sessions = [session];
        let roots = Roots::default();
        let guard = later_with(&roots);
        let plan_now = |guard: &Guard| {
            build_plan(
                &roots,
                &[],
                worktrees::find(&roots, &sessions),
                &scope(false, true),
                guard,
            )
        };

        let plan = plan_now(&guard);
        assert_eq!(plan.items().len(), 1, "{:?}", plan.refused());
        let item = &plan.items()[0];
        assert_eq!(item.kind, ItemKind::Worktree);
        assert_eq!(item.session_id, "feature");
        assert_eq!(item.title.as_deref(), Some("feature"));
        assert!(item.cwd.as_deref().is_some_and(|c| c.ends_with("app")));
        // Nothing beyond the main line yet: finished.
        assert_eq!(item.finished, Some(true));
        // A stash made on its branch: not finished.
        fs::write(wt.join("a.txt"), b"changed").unwrap();
        assert!(git(&wt, &["stash", "-q"]));
        assert_eq!(plan_now(&guard).items()[0].finished, Some(false));
        assert!(git(&wt, &["stash", "drop", "-q"]));

        // Untracked work stays.
        fs::write(wt.join("notes.txt"), b"wip").unwrap();
        assert_eq!(
            plan_now(&guard).refused()[0].reason,
            PruneRefusal::Uncommitted
        );
        fs::remove_file(wt.join("notes.txt")).unwrap();

        // A process working inside stays.
        let mut busy = later_with(&roots);
        busy.busy.push((42, "node".into(), wt.join("web")));
        assert_eq!(
            plan_now(&busy).refused()[0].reason,
            PruneRefusal::InUse {
                pid: 42,
                name: "node".into()
            }
        );

        // A commit only the detached HEAD holds stays.
        assert!(git(&wt, &["checkout", "-q", "--detach"]));
        fs::write(wt.join("b.txt"), b"b").unwrap();
        assert!(git(&wt, &["add", "b.txt"]));
        assert!(git(&wt, &["commit", "-q", "-m", "b"]));
        assert_eq!(
            plan_now(&guard).refused()[0].reason,
            PruneRefusal::CommitsOnNoBranch
        );
        assert!(git(&wt, &["checkout", "-q", "feature"]));
        assert!(git(&wt, &["merge", "-q", "--ff-only", "HEAD@{1}"]));

        // Clean again: move it to the Trash, then restore it and git still knows it.
        let plan = plan_now(&guard);
        assert_eq!(plan.items().len(), 1, "{:?}", plan.refused());
        // Its branch holds a commit the main line does not: not finished.
        assert_eq!(plan.items()[0].finished, Some(false));
        let trash = trash_in(&tmp.0);
        let report = execute(&plan, &trash, &guard);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert!(!wt.exists());
        assert!(
            repo.join("a.txt").is_file(),
            "the main checkout is untouched"
        );
        let batch = report.batch.unwrap();
        assert!(trash.bin().join("feature/b.txt").is_file());
        let restored = trash.restore(&batch, None).unwrap();
        assert!(restored.skipped.is_empty(), "{:?}", restored.skipped);
        assert!(git(&wt, &["status", "--porcelain"]));
        assert!(wt.join("b.txt").is_file());
    }

    #[test]
    fn counts_read_as_a_sentence() {
        use ItemKind::{DebugLog, Session, TempFile, Worktree};
        assert_eq!(kinds_label([]), "nothing");
        assert_eq!(kinds_label([Session]), "1 session");
        assert_eq!(kinds_label([DebugLog, TempFile]), "2 leftovers");
        assert_eq!(kinds_label([Worktree, Session]), "1 session and 1 worktree");
        assert_eq!(
            kinds_label([Session, Session, DebugLog, Worktree]),
            "2 sessions, 1 leftover, and 1 worktree"
        );
    }

    #[test]
    fn guard_reads_live_sessions() {
        let session = |agent: Agent, id: Option<&str>, cwd: Option<&str>| crate::LiveSession {
            agent,
            pid: 1,
            session_id: id.map(str::to_owned),
            title: None,
            cwd: cwd.map(PathBuf::from),
            status: crate::LiveStatus::Idle,
            status_since_ms: None,
            started_at_ms: None,
            entrypoint: None,
            transcript: None,
            process: yardmaster_core::ProcessTarget::default(),
            detached: Vec::new(),
            terminal: None,
            worktree: None,
            footprint: crate::Footprint::default(),
        };
        let live = LiveScan {
            sessions: vec![
                session(Agent::Codex, Some("child-thread"), None),
                session(Agent::ClaudeCode, None, Some("/work")),
                session(Agent::GeminiCli, None, None),
            ],
            ..LiveScan::default()
        };
        let guard = Guard::from_live(&live, 0);
        let rollout = [PathBuf::from("/c/rollout-2026-child-thread.jsonl")];
        assert!(
            guard.is_live(&Agent::Codex, "parent", None, &rollout),
            "folded child"
        );
        assert!(!guard.is_live(&Agent::Codex, "other", None, &[]));
        assert!(guard.is_live(&Agent::ClaudeCode, "x", Some(Path::new("/work")), &[]));
        assert!(!guard.is_live(&Agent::ClaudeCode, "x", Some(Path::new("/else")), &[]));
        assert!(
            guard.is_live(&Agent::GeminiCli, "any", None, &[]),
            "a Gemini CLI process whose session is unknown blocks every Gemini session"
        );
        assert_eq!(guard.unknown.len(), 2);
    }

    #[test]
    fn restore_session_rejects_parent_dir_in_root() {
        let tmp = Temp::new("restore-dotdot");
        let batch_dir = tmp.0.join("batch");
        let rel = PathBuf::from(format!("projects/demo/{ID}.jsonl"));
        let archived = batch_dir.join("claude-code").join(&rel);
        fs::create_dir_all(archived.parent().unwrap()).unwrap();
        fs::write(&archived, b"{}\n").unwrap();

        let session = ArchivedSession {
            kind: ItemKind::Session,
            agent: Agent::ClaudeCode,
            session_id: ID.into(),
            title: None,
            cwd: None,
            modified_ms: None,
            root: tmp.0.join("claude/.."),
            store: None,
            entries: vec![ArchivedPath { rel, bytes: 3 }],
        };
        let err = restore_session(&batch_dir, &session).unwrap_err();
        assert!(err.contains("plain absolute"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn restore_session_rejects_symlink_ancestor() {
        let tmp = Temp::new("restore-symlink");
        let batch_dir = tmp.0.join("batch");
        let outside = tmp.0.join("outside");
        let claude_root = tmp.0.join("claude");
        fs::create_dir_all(&outside).unwrap();
        fs::create_dir_all(&claude_root).unwrap();
        std::os::unix::fs::symlink(&outside, claude_root.join("projects")).unwrap();

        let rel = PathBuf::from(format!("projects/demo/{ID}.jsonl"));
        let archived = batch_dir.join("claude-code").join(&rel);
        fs::create_dir_all(archived.parent().unwrap()).unwrap();
        fs::write(&archived, b"{}\n").unwrap();

        let session = ArchivedSession {
            kind: ItemKind::Session,
            agent: Agent::ClaudeCode,
            session_id: ID.into(),
            title: None,
            cwd: None,
            modified_ms: None,
            root: claude_root,
            store: None,
            entries: vec![ArchivedPath { rel, bytes: 3 }],
        };
        let err = restore_session(&batch_dir, &session).unwrap_err();
        assert!(err.contains("symlink"), "{err}");
        assert!(!outside.join(format!("demo/{ID}.jsonl")).exists());
    }
}
