//! stdio MCP server for `yardmaster`.
//!
//! Thin wrapper over `yardmaster-core` and `yardmaster-agents`: every tool is a snapshot plus
//! formatting, and the only side effect (`kill_port`) goes through
//! [`yardmaster_core::kill_safely`] after the stricter agent policy in [`policy`]. Graceful
//! by default; `force` is explicit. `my_footprint` is read-only: an agent can see what
//! it holds and what earlier sessions left in its project, but the MCP server never
//! ends sessions or sweeps leftovers (the user does that from the CLI or the app).

// Tauri-style command macros need owned `Parameters`; the lint has no way to know.
#![allow(clippy::needless_pass_by_value)]

use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::{tool, tool_handler, tool_router, ErrorData, ServerHandler, ServiceExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use yardmaster_core::{
    free_port, kill_safely, AgentOwner, Config, Discovery, KillOptions, KillOutcome, McpSettings,
    PortEntry, PortProbe, Snapshot, Verdict, VerdictContext,
};

pub mod checks;
pub mod disk;
pub mod policy;
pub mod spotlight;
pub mod summary;

use policy::Refusal;
use summary::PortSummary;

/// Default `wait_for_port` timeout.
const DEFAULT_WAIT_MS: u64 = 30_000;
/// Hard cap so a stuck agent cannot park the server forever.
const MAX_WAIT_MS: u64 = 300_000;
/// Poll interval while waiting.
const WAIT_POLL: Duration = Duration::from_millis(250);

/// Instructions sent to the client at initialize time.
const INSTRUCTIONS: &str = "yardmaster shows what is listening on this machine's local ports \
and who started it (project, framework, git branch, AI agent session). Use list_ports before \
choosing a port, whois to learn who owns a busy port (its verdict says whether to reuse the \
server, stop a leftover, or use another port), get_free_port to pick one (stable_for gives a \
folder the same port every run), and \
wait_for_port after starting a dev server, get_usage for the tokens agents used, and my_footprint before finishing a task to see \
the processes and ports your session still holds. get_config shows what the agents on this \
machine load (MCP servers, skills, rule files and their drift, hooks, permissions, findings) \
and audit_session lists what a session did (tool calls with risk flags, commands, files \
written; your own session by default); both are read-only. doctor summarizes what needs \
attention; check_secrets (before committing or sharing config), check_rules, and check_skills \
drill down, with the fix for the user to apply; get_limits shows plan limits left; \
disk_footprint shows what dev data fills the disk (read-only; the user cleans in the app); \
search_history finds how something was done in an earlier session; spotlight_status (macOS) shows which dev folders Spotlight indexes (read-only). kill_port stops a process gracefully (SIGTERM, \
wait, verify); pass force=true only if the graceful attempt reported still_running. It \
refuses databases, Docker, editors, OS services, other users' processes, apps that are not a dev \
server unless an agent started them, and servers that a different, still-running agent session \
started; in those cases ask the user instead.";

/// The MCP server. Cheap to clone; the discovery engine is shared.
#[derive(Clone)]
pub struct YardmasterServer {
    discovery: Arc<Mutex<Discovery>>,
    /// Agent session that launched this server, if any (usually the calling agent).
    self_owner: Option<AgentOwner>,
    /// The tools on offer: every tool minus the ones `Config.mcp.disabled_tools` names.
    tool_router: ToolRouter<Self>,
}

impl std::fmt::Debug for YardmasterServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YardmasterServer")
            .field("self_owner", &self.self_owner)
            .finish_non_exhaustive()
    }
}

impl Default for YardmasterServer {
    fn default() -> Self {
        Self::new()
    }
}

/// Arguments for `list_ports`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListArgs {
    /// Include system daemons, editor helpers, and other users' processes.
    #[serde(default)]
    pub include_hidden: bool,
    /// Only servers that look abandoned (agent session ended, folder deleted).
    #[serde(default)]
    pub only_orphans: bool,
    /// Include bound UDP sockets as well as TCP listeners.
    #[serde(default)]
    pub include_udp: bool,
}

/// A single port argument.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct PortArg {
    /// TCP port number.
    pub port: u16,
}

/// Arguments for `get_free_port`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct FreePortArgs {
    /// First port to try (default 3000).
    pub from: Option<u16>,
    /// Last port to try (default 3999).
    pub to: Option<u16>,
    /// A folder path; returns that folder's stable port, the same every run while it is
    /// free (or already held by a server running from that folder).
    pub stable_for: Option<String>,
}

/// Arguments for `kill_port`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct KillArgs {
    /// TCP port whose owning process should be stopped.
    pub port: u16,
    /// Escalate to SIGKILL (`taskkill /F`) if the process ignores the graceful stop.
    /// Only pass this after a previous call reported `still_running`.
    #[serde(default)]
    pub force: bool,
    /// Milliseconds to wait after the graceful signal (default 3000).
    pub grace_ms: Option<u64>,
}

/// Arguments for `wait_for_port`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct WaitArgs {
    /// TCP port to watch.
    pub port: u16,
    /// Give up after this many milliseconds (default 30000, max 300000).
    pub timeout_ms: Option<u64>,
    /// Wait for the port to become free instead of listening.
    #[serde(default)]
    pub until_free: bool,
}

/// Result of `list_ports`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListOutput {
    /// Matching listeners, sorted by port.
    pub ports: Vec<PortSummary>,
    /// Caveats, e.g. sockets that could not be attributed without elevated rights.
    pub notes: Vec<String>,
}

/// Result of `whois`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WhoisOutput {
    /// The port asked about.
    pub port: u16,
    /// Whether a visible process is listening on it.
    pub listening: bool,
    /// The listener, when visible.
    pub listener: Option<PortSummary>,
    /// When nothing is visible: whether the port could be bound, and if not, why.
    pub probe: Option<ProbeOutput>,
    /// What to do about the port: who holds it and whether to bind, reuse, stop it and
    /// retry, or use another port.
    pub verdict: VerdictOutput,
}

/// A [`Verdict`] with its enums as plain strings (the core crate has no schema types).
#[derive(Debug, Serialize, JsonSchema)]
pub struct VerdictOutput {
    /// The port asked about.
    pub port: u16,
    /// Who holds it: `free`, `unbindable`, `own_session`, `other_live_session`,
    /// `ended_session`, `protected`, `other_user`, or `human`.
    pub kind: String,
    /// What to do: `bind`, `reuse`, `stop_then_retry` (a leftover; stop it with `kill_port`,
    /// then bind), or `use_another_port`.
    pub action: String,
    /// One or two sentences to act on.
    pub message: String,
    /// A free port to use instead, when `action` is `use_another_port` or `stop_then_retry`.
    pub alternative: Option<u16>,
    /// The listener's pid, when something listens.
    pub pid: Option<u32>,
    /// True when the listener runs in the caller's project.
    pub same_project: bool,
}

impl From<Verdict> for VerdictOutput {
    fn from(v: Verdict) -> Self {
        Self {
            port: v.port,
            kind: v.kind.as_str().into(),
            action: v.action.as_str().into(),
            message: v.message,
            alternative: v.alternative,
            pid: v.pid,
            same_project: v.same_project,
        }
    }
}

/// Flattened [`PortProbe`].
#[derive(Debug, Serialize, JsonSchema)]
pub struct ProbeOutput {
    /// `free` or `bound`.
    pub state: String,
    /// OS error when bound.
    pub error: Option<String>,
    /// Likely explanation when bound.
    pub hint: Option<String>,
}

/// Result of `get_free_port`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FreePortOutput {
    /// A port that was free at the time of the call; with `stable_for`, possibly the one
    /// the folder's own server already holds (see `running_here`).
    pub port: u16,
    /// With `stable_for`: the folder's own port from its hash. Differs from `port` when
    /// something else holds it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred: Option<u16>,
    /// With `stable_for`: true when `port` is already held by a server running from that
    /// folder, so reuse it instead of starting another.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub running_here: Option<bool>,
}

/// Result of `kill_port`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct KillOutput {
    /// The port asked about.
    pub port: u16,
    /// Process that was (or would have been) stopped.
    pub pid: Option<u32>,
    /// Its name.
    pub process: Option<String>,
    /// `terminated`, `forced`, `already_gone`, `still_running`, `refused`,
    /// `permission_denied`, or `not_listening`.
    pub outcome: String,
    /// Human-readable detail, always set for refusals.
    pub detail: Option<String>,
    /// Whether the port was free when the call returned.
    pub port_free: bool,
    /// Set when a supervisor (nodemon, pm2, launchd…) is likely to restart it.
    pub supervisor_hint: Option<String>,
    /// Wall time spent.
    pub elapsed_ms: u64,
}

/// Result of `my_footprint`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FootprintOutput {
    /// Whether the agent session that launched this server was found.
    pub found: bool,
    /// `Claude Code`, `Codex`, …
    pub agent: Option<String>,
    /// Vendor session id.
    pub session_id: Option<String>,
    /// The agent's own PID.
    pub agent_pid: Option<u32>,
    /// Processes in the session's tree, including backgrounded ones that left it.
    pub processes: usize,
    /// Resident memory of those processes, in MB.
    pub memory_mb: u64,
    /// Ports those processes listen on.
    pub ports: Vec<u16>,
    /// Most common process names below the agent.
    pub children: Vec<String>,
    /// Backgrounded processes that left the agent's tree but still belong to it.
    pub detached: Vec<ProcessOutput>,
    /// Processes that earlier, ended sessions left running in this project.
    pub left_in_this_project: Vec<LeftoverOutput>,
    /// What to do with the above.
    pub hint: String,
}

/// One process.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ProcessOutput {
    /// PID.
    pub pid: u32,
    /// Kernel process name.
    pub name: String,
}

/// One leftover of an ended session.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LeftoverOutput {
    /// PID of the tree's root.
    pub pid: u32,
    /// Redacted command line.
    pub command: String,
    /// Ports the tree listens on.
    pub ports: Vec<u16>,
    /// Resident memory of the tree, in MB.
    pub memory_mb: u64,
    /// `session_ended` or `session_unknown`.
    pub reason: String,
}

/// Arguments for `get_usage`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct UsageArgs {
    /// Local calendar days to cover, today included (default 7; 1 = today; 0 = all).
    pub days: Option<u32>,
    /// Only `claude` (Claude Code), `codex`, `gemini` (Gemini CLI), `opencode`, `cursor`, `antigravity`, `pi`, `qwen` (Qwen Code), or `kimi` (Kimi Code) sessions.
    pub agent: Option<String>,
    /// Only sessions that ran in this folder or below it (absolute path).
    pub project: Option<String>,
}

/// Result of `get_usage`. Token counts only; yardmaster keeps no price table.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UsageOutput {
    /// First local day covered (`YYYY-MM-DD`), when anything is covered.
    pub from: Option<String>,
    /// Today, local (`YYYY-MM-DD`).
    pub to: String,
    /// All tokens in the period, split by kind.
    pub total: TokenSplit,
    /// Sessions with any use in the period.
    pub sessions: usize,
    /// Tokens per local day, oldest first.
    pub days: Vec<UsageBucket>,
    /// Tokens per agent, largest first.
    pub agents: Vec<UsageBucket>,
    /// Tokens per working folder, largest first (at most 10).
    pub projects: Vec<UsageBucket>,
    /// Tokens per model, largest first.
    pub models: Vec<UsageBucket>,
    /// Tokens per model provider (Anthropic, DeepSeek, …), largest first; empty key = unknown.
    pub providers: Vec<UsageBucket>,
    /// The largest sessions (at most 10).
    pub top_sessions: Vec<SessionTokens>,
    /// Codex's last reported plan limits; absent when Codex never reported any.
    pub codex_limits: Option<LimitsOutput>,
    /// Claude Code's last relayed plan limits; absent until the user pipes Claude Code's
    /// statusLine input to `yardmaster limits relay`, or when Claude Code is filtered out.
    pub claude_limits: Option<LimitsOutput>,
    /// Agents with sessions in the period that keep no token counts on disk (Cursor):
    /// their use is missing from every number above.
    pub untracked: Vec<UntrackedOutput>,
}

/// An agent used in the period whose tokens are not on disk.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UntrackedOutput {
    /// Agent label (`Cursor`).
    pub agent: String,
    /// Its sessions with activity in the period.
    pub sessions: usize,
}

/// Tokens by kind.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TokenSplit {
    /// Every token: input, cache reads and writes, output.
    pub total: u64,
    /// Uncached input.
    pub input: u64,
    /// Input served from the prompt cache.
    pub cache_read: u64,
    /// Input written to the prompt cache.
    pub cache_write: u64,
    /// Output, reasoning included.
    pub output: u64,
}

/// Tokens of one day, agent, folder, or model.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UsageBucket {
    /// The date, agent, folder, or model (empty when not recorded).
    pub key: String,
    /// Tokens.
    pub tokens: u64,
    /// Sessions that contributed.
    pub sessions: usize,
}

/// One session's tokens in the period.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SessionTokens {
    /// `Claude Code`, `Codex`, ….
    pub agent: String,
    /// Vendor session id.
    pub id: String,
    /// Working folder, when recorded.
    pub cwd: Option<String>,
    /// Tokens.
    pub tokens: u64,
}

/// A rate-limit snapshot.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LimitsOutput {
    /// When the agent reported it (RFC 3339); it may be old.
    pub as_of: String,
    /// The plan, when reported.
    pub plan: Option<String>,
    /// The windows, shortest first.
    pub windows: Vec<WindowOutput>,
}

/// One rate-limit window.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WindowOutput {
    /// `5-hour`, `weekly`, `30-day`, ….
    pub window: String,
    /// Percent used at `as_of`.
    pub used_percent: f64,
    /// When the window resets (RFC 3339), when reported.
    pub resets_at: Option<String>,
    /// True when that reset has already happened, so `used_percent` is out of date.
    pub reset_since: bool,
    /// The models a weekly window is limited to (`Sonnet`, `Opus`); absent for a window
    /// over every model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

/// Result of `wait_for_port`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WaitOutput {
    /// The port watched.
    pub port: u16,
    /// True when the condition was met before the timeout.
    pub satisfied: bool,
    /// How long the call waited.
    pub waited_ms: u64,
    /// The listener when the port is listening at return time.
    pub listener: Option<PortSummary>,
}

/// Arguments for `get_config`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ConfigArgs {
    /// Which section: `mcp`, `skills`, `rules`, `hooks`, `permissions`, `findings`, or
    /// `all` (default). Other sections come back empty.
    pub what: Option<String>,
    /// A folder (absolute path): keep user-level items plus those of this project.
    pub project: Option<String>,
}

/// Arguments for `audit_session`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct AuditArgs {
    /// Vendor session id; default: the session that launched this server.
    pub session_id: Option<String>,
    /// Only actions with at least one risk flag (default false).
    pub risky_only: Option<bool>,
}

/// Result of `get_config`. Never carries secret values, env values, or arguments.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct ConfigOutput {
    /// MCP servers, the same server in several agents grouped (at most 500).
    pub mcp: Vec<ConfigMcp>,
    /// Skills and where they are installed (at most 500).
    pub skills: Vec<ConfigSkill>,
    /// `CLAUDE.md`, `AGENTS.md`, and the like (at most 500).
    pub rules: Vec<ConfigRule>,
    /// Pairs of rule files for one folder that different agents read (at most 500).
    pub drift: Vec<ConfigDrift>,
    /// Hooks (at most 500).
    pub hooks: Vec<ConfigHook>,
    /// Permission settings (at most 500).
    pub permissions: Vec<ConfigPermission>,
    /// What deserves a look (at most 500).
    pub findings: Vec<ConfigFinding>,
    /// Problems reading configuration (at most 500).
    pub notes: Vec<String>,
}

/// One MCP server, possibly configured in several agents.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigMcp {
    /// The name in the first file that has it.
    pub name: String,
    /// Agents that have it.
    pub agents: Vec<String>,
    /// `stdio <command>` or `http <url>` (no arguments, no query string).
    pub transport: String,
    /// False when every entry is disabled.
    pub enabled: bool,
    /// Whether a file holds a credential for it (the value is not shown).
    pub has_secrets: bool,
    /// Where each agent has it.
    pub entries: Vec<ConfigMcpEntry>,
}

/// One agent's entry for an MCP server.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigMcpEntry {
    /// The agent.
    pub agent: String,
    /// `user`, `project`, or `local`.
    pub scope: String,
    /// The project it is limited to.
    pub project: Option<String>,
    /// The file.
    pub source: String,
}

/// One skill.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigSkill {
    /// Folder name.
    pub name: String,
    /// Front-matter description.
    pub description: Option<String>,
    /// The canonical copy, when there is one.
    pub canonical: Option<String>,
    /// True when a copy no longer matches the canonical one.
    pub stale: bool,
    /// Every place it is installed.
    pub installs: Vec<ConfigSkillInstall>,
}

/// One installed copy of a skill.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigSkillInstall {
    /// The agent that loads it.
    pub agent: String,
    /// `user`, `project`, or `local`.
    pub scope: String,
    /// The project, for project scope.
    pub project: Option<String>,
    /// The folder.
    pub path: String,
    /// `link`, `copy`, or `native`.
    pub link: String,
    /// For a copy: whether it matches the canonical one.
    pub in_sync: Option<bool>,
}

/// One rule file.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigRule {
    /// `CLAUDE.md`, `AGENTS.md`, …
    pub kind: String,
    /// Agents that read it.
    pub readers: Vec<String>,
    /// `user`, `project`, or `local`.
    pub scope: String,
    /// The project, for project scope.
    pub project: Option<String>,
    /// The file.
    pub path: String,
    /// Line count.
    pub lines: u32,
}

/// Two rule files for one folder.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigDrift {
    /// The project, or none for the user-level pair.
    pub project: Option<String>,
    /// First file.
    pub left: String,
    /// Second file.
    pub right: String,
    /// `same`, `linked`, `imported`, or `different`.
    pub state: String,
}

/// One hook.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigHook {
    /// The agent.
    pub agent: String,
    /// `user`, `project`, or `local`.
    pub scope: String,
    /// The project, when scoped to one.
    pub project: Option<String>,
    /// Event name.
    pub event: String,
    /// Tool matcher.
    pub matcher: Option<String>,
    /// Hook kind.
    pub kind: String,
    /// Command line (redacted by the reader).
    pub command: Option<String>,
    /// The file.
    pub source: String,
}

/// One permission setting.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigPermission {
    /// The agent.
    pub agent: String,
    /// `user`, `project`, or `local`.
    pub scope: String,
    /// The project, when scoped to one.
    pub project: Option<String>,
    /// Setting name.
    pub setting: String,
    /// Values as written.
    pub values: Vec<String>,
    /// The file.
    pub source: String,
}

/// One finding.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigFinding {
    /// `warn` or `info`.
    pub severity: String,
    /// Machine-friendly kind.
    pub code: String,
    /// The agent concerned.
    pub agent: Option<String>,
    /// The project concerned.
    pub project: Option<String>,
    /// The file to open.
    pub source: String,
    /// One sentence.
    pub message: String,
}

/// Result of `audit_session`.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct AuditOutput {
    /// Whether the session was found.
    pub found: bool,
    /// `Claude Code`, `Codex`, ….
    pub agent: Option<String>,
    /// Vendor session id.
    pub session_id: Option<String>,
    /// Working folder.
    pub cwd: Option<String>,
    /// Tool calls in order (at most 500; see `truncated`).
    pub actions: Vec<AuditAction>,
    /// True when `actions`, `commands`, or `files_written` was cut.
    pub truncated: bool,
    /// Distinct shell commands, most frequent first (at most 200).
    pub commands: Vec<AuditCommand>,
    /// Distinct paths written or edited (at most 500).
    pub files_written: Vec<String>,
    /// Totals per kind (not affected by `risky_only` or truncation).
    pub counts: Option<AuditCounts>,
    /// What to do or why nothing was found.
    pub hint: String,
}

/// One tool call.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AuditAction {
    /// Position among the session's tool calls, from 0.
    pub index: usize,
    /// RFC 3339 timestamp, when recorded.
    pub at: Option<String>,
    /// `command`, `write`, `edit`, `read`, `search`, `fetch`, `subagent`, `other`.
    pub kind: String,
    /// The vendor's tool name.
    pub tool: String,
    /// Command, path, URL, or query (at most 200 characters).
    pub target: Option<String>,
    /// Risk flags, e.g. `deletes recursively`; empty for most actions.
    pub risks: Vec<String>,
}

/// A command and how often it ran.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AuditCommand {
    /// The command line.
    pub text: String,
    /// Times run.
    pub count: u32,
}

/// Action totals.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AuditCounts {
    /// Shell commands.
    pub commands: u32,
    /// Writes and edits.
    pub writes: u32,
    /// File reads.
    pub reads: u32,
    /// Web fetches and searches.
    pub fetches: u32,
    /// File searches.
    pub searches: u32,
    /// Everything else.
    pub other: u32,
    /// Actions with at least one risk flag.
    pub risky: u32,
}

type ToolResult<T> = Result<Json<T>, ErrorData>;

#[tool_router]
impl YardmasterServer {
    /// Create a server and work out which agent session launched it.
    #[must_use]
    pub fn new() -> Self {
        let settings = match Config::load() {
            Ok(config) => config.mcp,
            Err(e) => {
                eprintln!("yardmaster-mcp: config not read, every tool stays on: {e}");
                McpSettings::default()
            }
        };
        Self::with_settings(&settings)
    }

    /// Like [`YardmasterServer::new`], offering only the tools `settings` leaves on.
    #[must_use]
    pub fn with_settings(settings: &McpSettings) -> Self {
        let mut discovery = Discovery::new();
        let self_owner = discovery.self_owner();
        let mut tool_router = Self::tool_router();
        for name in &settings.disabled_tools {
            tool_router.remove_route(name);
        }
        Self {
            discovery: Arc::new(Mutex::new(discovery)),
            self_owner,
            tool_router,
        }
    }

    async fn snapshot(&self) -> Result<Snapshot, ErrorData> {
        let discovery = Arc::clone(&self.discovery);
        tokio::task::spawn_blocking(move || {
            discovery
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .snapshot()
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))
    }

    fn load_config() -> Config {
        Config::load().unwrap_or_default()
    }

    async fn load_config_async() -> Result<Config, ErrorData> {
        tokio::task::spawn_blocking(Self::load_config)
            .await
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))
    }

    #[tool(
        name = "list_ports",
        description = "List every TCP port something is listening on locally, with the owning \
                       process, project, framework, git branch, and the AI agent session that \
                       started it. Hidden system/editor ports are excluded unless asked.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn list_ports(&self, Parameters(args): Parameters<ListArgs>) -> ToolResult<ListOutput> {
        let snapshot = self.snapshot().await?;
        let config = Self::load_config_async().await?;
        let ports = snapshot
            .entries
            .iter()
            .filter(|e| args.include_udp || e.protocol == yardmaster_core::Protocol::Tcp)
            .filter(|e| args.include_hidden || !e.classification.hidden_by_default)
            .filter(|e| !args.only_orphans || e.orphan.is_some())
            .map(|e| PortSummary::from_entry(e, &config))
            .collect();
        Ok(Json(ListOutput {
            ports,
            notes: snapshot.notes,
        }))
    }

    #[tool(
        name = "whois",
        description = "Everything known about one TCP port: process, project, framework, branch, \
                       agent session, orphan status. When nothing visible is listening, reports \
                       whether the port can be bound and, if not, why (another user, reserved \
                       range). Always includes a verdict for an agent that wants to bind the \
                       port: kind (who holds it), action (bind, reuse the running server, \
                       stop_then_retry for a leftover of an ended session, or use_another_port), \
                       a message to act on, and a free alternative port when the action is to \
                       use another one.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn whois(&self, Parameters(args): Parameters<PortArg>) -> ToolResult<WhoisOutput> {
        if args.port == 0 {
            return Err(ErrorData::invalid_params(
                "`port` must be between 1 and 65535",
                None,
            ));
        }
        let snapshot = self.snapshot().await?;
        let me = self.self_owner.clone();
        let port = args.port;
        let out = tokio::task::spawn_blocking(move || {
            let config = Self::load_config();
            let cwd = std::env::current_dir().ok();
            let ctx = VerdictContext {
                me: me.as_ref(),
                cwd: cwd.as_deref(),
                extra_protected: &config.protected,
            };
            if let Some(entry) = snapshot.tcp(port) {
                let listener = PortSummary::from_entry(entry, &config);
                let verdict = yardmaster_core::verdict::verdict(&snapshot, port, &ctx);
                return WhoisOutput {
                    port,
                    listening: true,
                    listener: Some(listener),
                    probe: None,
                    verdict: verdict.into(),
                };
            }
            // Probe once and feed the result into `verdict::classify` so we never bind-probe twice.
            let raw_probe = free_port::probe(port);
            let mut verdict =
                yardmaster_core::verdict::classify(port, None, Some(&raw_probe), &ctx);
            if verdict.action == yardmaster_core::VerdictAction::UseAnotherPort {
                let alt = port
                    .checked_add(1)
                    .and_then(|from| {
                        free_port::find(&snapshot, from, port.saturating_add(100)).ok()
                    })
                    .or_else(|| {
                        let (from, to) = free_port::DEFAULT_RANGE;
                        free_port::find(&snapshot, from, to).ok()
                    });
                if let Some(alt) = alt {
                    verdict.alternative = Some(alt);
                    let _ = write!(verdict.message, " Use port {alt} instead.");
                }
            }
            WhoisOutput {
                port,
                listening: false,
                listener: None,
                probe: Some(probe_output(raw_probe)),
                verdict: verdict.into(),
            }
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Json(out))
    }

    #[tool(
        name = "get_free_port",
        description = "Return a TCP port nobody is listening on, checked against the socket table \
                       and by actually binding it. Default range 3000-3999. Pass stable_for (a \
                       folder path) to get that folder's own port instead: the same one every \
                       run while it is free, so a worktree always lands on the same port; \
                       running_here=true means a server from that folder already holds it, so \
                       reuse it.",
        annotations(read_only_hint = true)
    )]
    async fn get_free_port(
        &self,
        Parameters(args): Parameters<FreePortArgs>,
    ) -> ToolResult<FreePortOutput> {
        let from = args.from.unwrap_or(free_port::DEFAULT_RANGE.0);
        let to = args.to.unwrap_or(free_port::DEFAULT_RANGE.1);
        if from == 0 {
            return Err(ErrorData::invalid_params(
                "`from` must be between 1 and 65535",
                None,
            ));
        }
        if from > to {
            return Err(ErrorData::invalid_params(
                "`from` must not exceed `to`",
                None,
            ));
        }
        let stable_for = args.stable_for.filter(|dir| !dir.trim().is_empty());
        let snapshot = self.snapshot().await?;
        let found = tokio::task::spawn_blocking(move || match stable_for {
            Some(dir) => {
                free_port::stable(&snapshot, Path::new(&dir), from, to).map(|s| FreePortOutput {
                    port: s.port,
                    preferred: Some(s.preferred),
                    running_here: Some(s.running_here),
                })
            }
            None => free_port::find(&snapshot, from, to).map(|port| FreePortOutput {
                port,
                preferred: None,
                running_here: None,
            }),
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Json(found))
    }

    #[tool(
        name = "kill_port",
        description = "Stop the process listening on a TCP port. Graceful by default: SIGTERM, \
                       wait, verify the port is free. Pass force=true only after a call reported \
                       still_running. Refuses databases, Docker, editors, OS services, other \
                       users' processes, apps that are not a dev server unless an agent started \
                       them, and servers started by a different agent session that is still \
                       running.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false
        )
    )]
    async fn kill_port(&self, Parameters(args): Parameters<KillArgs>) -> ToolResult<KillOutput> {
        if args.port == 0 {
            return Err(ErrorData::invalid_params(
                "`port` must be between 1 and 65535",
                None,
            ));
        }
        let snapshot = self.snapshot().await?;
        let me = self.self_owner.clone();
        let port = args.port;
        let force = args.force;
        let grace_ms = args.grace_ms;
        let out =
            tokio::task::spawn_blocking(move || -> Result<KillOutput, yardmaster_core::Error> {
                let Some(target) = snapshot.tcp(port).cloned() else {
                    return Ok(KillOutput {
                        port,
                        pid: None,
                        process: None,
                        outcome: "not_listening".into(),
                        detail: Some("nothing visible is listening on that port".into()),
                        port_free: matches!(free_port::probe(port), PortProbe::Free),
                        supervisor_hint: None,
                        elapsed_ms: 0,
                    });
                };
                let config = Self::load_config();
                if let Some(refusal) = policy::check(&target, me.as_ref(), &config.protected) {
                    return Ok(refused(&target, &refusal));
                }
                let options = KillOptions {
                    grace: Duration::from_millis(grace_ms.unwrap_or(3000).min(60_000)),
                    force_after_grace: force,
                    kill_tree: true,
                    allow_protected: false,
                    protected: config.protected,
                };
                let report = kill_safely(&target, &options)?;
                Ok(kill_output(&report))
            })
            .await
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Json(out))
    }

    #[tool(
        name = "my_footprint",
        description = "What the calling agent session holds right now: its processes \
                       (including servers it backgrounded), memory, and listening ports, plus \
                       processes earlier sessions left running in the same project. \
                       Read-only. Call it before finishing a task and stop servers you no \
                       longer need with kill_port.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn my_footprint(&self) -> ToolResult<FootprintOutput> {
        let snapshot = self.snapshot().await?;
        let scan = tokio::task::spawn_blocking(move || {
            let protected = Self::load_config().protected;
            let mut scanner = yardmaster_agents::LiveScanner::new();
            scanner.set_protected(protected);
            scanner.scan(Some(&snapshot))
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Json(footprint_output(&scan, std::process::id())))
    }

    #[tool(
        name = "get_usage",
        description = "Tokens AI coding agents (Claude Code, Codex, Gemini CLI, OpenCode, Cursor, Antigravity, Pi, Qwen Code, Kimi Code) used on this machine, per \
                       local day, agent, project folder, model, and model provider, plus the largest sessions \
                       and the last plan limits Codex and Claude Code reported (Claude Code's \
                       only when the user relays its statusLine to `yardmaster limits relay`; \
                       other agents keep none on disk). Read from local files; token counts \
                       only, no cost. Default: the last 7 days.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn get_usage(&self, Parameters(args): Parameters<UsageArgs>) -> ToolResult<UsageOutput> {
        let agent = parse_agent(args.agent.as_deref())?;
        let want_claude = agent
            .as_ref()
            .is_none_or(|a| *a == yardmaster_core::Agent::ClaudeCode);
        let options = yardmaster_agents::UsageOptions {
            days: args.days.unwrap_or(7),
            agent,
            project: args.project.filter(|p| !p.is_empty()).map(Into::into),
        };
        let (report, claude) = tokio::task::spawn_blocking(move || {
            let scan = yardmaster_agents::scan_all();
            let claude = want_claude
                .then(yardmaster_core::config::data_dir)
                .flatten()
                .and_then(|d| yardmaster_agents::claude_limits(&d));
            // The app's usage ledger keeps sessions whose transcripts were deleted;
            // read only, never written here.
            let sessions = yardmaster_agents::ledger::with_saved(scan.sessions);
            // Cursor's tokens, as the app last read them from cursor.com.
            let sessions = yardmaster_agents::cursor_usage::with_account_here(sessions);
            (yardmaster_agents::usage(&sessions, &options), claude)
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Json(usage_output(&report, claude.as_ref(), now_ms())))
    }

    #[tool(
        name = "get_config",
        description = "What the AI coding agents on this machine load: MCP servers (grouped by \
                       identity, with which agents have each), skills (where installed, links vs \
                       copies, stale), rule files (CLAUDE.md / AGENTS.md and drift between them), \
                       hooks, permissions, and findings (warnings/info). Read from local config \
                       files only.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn get_config(
        &self,
        Parameters(args): Parameters<ConfigArgs>,
    ) -> ToolResult<ConfigOutput> {
        let section =
            Section::parse(args.what.as_deref()).map_err(|e| ErrorData::invalid_params(e, None))?;
        let project = args
            .project
            .filter(|p| !p.trim().is_empty())
            .map(std::path::PathBuf::from);
        let out = tokio::task::spawn_blocking(move || {
            let inv = inventory_here(project.as_deref())?;
            Some(config_output(&inv, section))
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        .ok_or_else(|| ErrorData::internal_error("no home directory known", None))?;
        Ok(Json(out))
    }

    #[tool(
        name = "audit_session",
        description = "What an agent session actually did: every tool call in order (kind, \
                       target, risk flags), distinct commands run, files written, and counts. \
                       Defaults to the calling session; pass session_id to audit another. \
                       Read-only.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn audit_session(
        &self,
        Parameters(args): Parameters<AuditArgs>,
    ) -> ToolResult<AuditOutput> {
        let wanted = args
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let snapshot = if wanted.is_none() {
            Some(self.snapshot().await?)
        } else {
            None
        };
        let risky_only = args.risky_only.unwrap_or(false);
        let out = tokio::task::spawn_blocking(move || {
            let id = if let Some(id) = wanted {
                id
            } else {
                let protected = Self::load_config().protected;
                let Some(id) = own_session_id(protected, snapshot.as_ref()) else {
                    return Ok(not_found(NO_OWN_SESSION));
                };
                id
            };
            let scan = yardmaster_agents::scan_all();
            let session = match checks::pick_session(&scan.sessions, &id) {
                Ok(s) => s,
                Err(hint) => return Ok(not_found(&hint)),
            };
            yardmaster_agents::hygiene::audit(session).map(|a| {
                let meta = SessionMeta {
                    agent: session.agent.label(),
                    id: session.id.clone(),
                    cwd: session.cwd.as_deref().map(path_str),
                };
                audit_output(meta, &a, risky_only)
            })
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        .map_err(|e: yardmaster_agents::Error| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Json(out))
    }

    #[tool(
        name = "check_secrets",
        description = "Find API keys, tokens, and other credentials left in the agents' config files or in one session transcript. Call it before committing, sharing, or \
                       publishing config, or when you suspect a key leaked into a transcript. \
                       scope \"config\" (default) scans the files the agents load (MCP configs, \
                       settings, rule files); scope \"session\" scans one stored session (yours by \
                       default, or session_id). Reports each credential's kind, key name, \
                       confidence, fingerprint, a masked preview, and file:line places; the value \
                       itself is never returned. Never scans every transcript (that is `yardmaster \
                       hygiene`). since_last: true also marks each credential is_new against the \
                       Yardmaster app's record of full scans and returns that record's latest \
                       run (time, high and medium counts, the credentials it found new). \
                       Read-only.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn check_secrets(
        &self,
        Parameters(args): Parameters<checks::SecretsArgs>,
    ) -> ToolResult<checks::SecretsOutput> {
        let scope = match args.scope.as_deref().map(str::trim) {
            None | Some("" | "config") => "config",
            Some("session") => "session",
            Some(other) => {
                return Err(ErrorData::invalid_params(
                    format!("unknown scope `{other}`; use `config` or `session`"),
                    None,
                ))
            }
        };
        let wanted = args
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let snapshot = if scope == "session" && wanted.is_none() {
            Some(self.snapshot().await?)
        } else {
            None
        };
        let since_last = args.since_last;
        let out = tokio::task::spawn_blocking(move || {
            let protected = if scope == "session" && wanted.is_none() {
                Self::load_config().protected
            } else {
                Vec::new()
            };
            let (mut out, report) = secrets_for(scope, wanted, protected, snapshot.as_ref())?;
            if since_last {
                // Read only: the app owns the record and its baseline.
                let log = yardmaster_core::config::data_dir()
                    .map(|d| yardmaster_agents::hygiene::ScanLog::load(&d))
                    .unwrap_or_default();
                if let Some(report) = report.as_ref() {
                    if out.found {
                        checks::add_since_last(&mut out, report, &log);
                    }
                }
            }
            Some(out)
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        .ok_or_else(|| ErrorData::internal_error("no home directory known", None))?;
        Ok(Json(out))
    }

    #[tool(
        name = "check_rules",
        description = "Check the rule files (CLAUDE.md, AGENTS.md, GEMINI.md, ...) for the user \
                       and project: which agents read each, and where two files for one folder \
                       have drifted apart (what differs, how many lines stop loading if one \
                       imports the other). Each drift carries a read-only preview of the fix \
                       (a diff) and the command the user runs to apply it; nothing is changed. \
                       Call it when instructions seem to be ignored by one agent, or before \
                       editing CLAUDE.md or AGENTS.md. Pass project to keep user-level files plus \
                       one folder's.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn check_rules(
        &self,
        Parameters(args): Parameters<checks::RulesArgs>,
    ) -> ToolResult<checks::RulesOutput> {
        let project = args
            .project
            .filter(|p| !p.is_empty())
            .map(std::path::PathBuf::from);
        let out = tokio::task::spawn_blocking(move || {
            let inv = inventory_here(project.as_deref())?;
            Some(checks::rules_output(&inv))
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        .ok_or_else(|| ErrorData::internal_error("no home directory known", None))?;
        Ok(Json(out))
    }

    #[tool(
        name = "check_skills",
        description = "Check the skills agents load: broken links, stale copies that differ from \
                       ~/.agents/skills, SKILL.md files that are missing front matter or invalid, \
                       and skills one agent has that others lack. Each problem comes with the \
                       command (`yardmaster skills link ...`) or the place in the Yardmaster app \
                       that fixes it; the user applies it, this tool changes nothing. Call it when \
                       a skill does not show up in an agent.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn check_skills(&self) -> ToolResult<checks::SkillsCheckOutput> {
        let out = tokio::task::spawn_blocking(|| {
            let inv = inventory_here(None)?;
            Some(checks::skills_output(&inv))
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        .ok_or_else(|| ErrorData::internal_error("no home directory known", None))?;
        Ok(Json(out))
    }

    #[tool(
        name = "doctor",
        description = "One cheap health summary of this machine's agent setup: counts and the \
                       top findings across MCP servers, skills, rule-file drift, hooks, \
                       permissions, credentials in config files (counts by kind only), processes \
                       left behind by ended agent sessions, and plan limits above 80 %. Each \
                       finding has a severity and a fix hint (a command, or \"ask the user to \
                       open Yardmaster -> ...\"). Call it at the start of a session or when \
                       something feels off, then drill down with check_secrets, check_rules, \
                       check_skills, get_limits, or my_footprint. Pass project to scope it. \
                       Read-only.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn doctor(
        &self,
        Parameters(args): Parameters<checks::DoctorArgs>,
    ) -> ToolResult<checks::DoctorOutput> {
        let snapshot = self.snapshot().await?;
        let project = args
            .project
            .filter(|p| !p.trim().is_empty())
            .map(std::path::PathBuf::from);
        let out = tokio::task::spawn_blocking(move || {
            use yardmaster_agents::hygiene::{scan_secrets, SecretOptions};
            let protected = Self::load_config().protected;
            let inv = inventory_here(project.as_deref())?;
            let files = inv.sources.iter().map(|s| s.path.clone()).collect();
            let secrets = scan_secrets(
                &[],
                &SecretOptions {
                    files,
                    ..SecretOptions::default()
                },
            );
            let mut scanner = yardmaster_agents::LiveScanner::new();
            scanner.set_protected(protected);
            let live = scanner.scan(Some(&snapshot));
            let limits = stored_limits();
            Some(checks::doctor_output(
                &inv,
                &secrets,
                &live,
                &limits,
                project.as_deref(),
                now_ms(),
            ))
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        .ok_or_else(|| ErrorData::internal_error("no home directory known", None))?;
        Ok(Json(out))
    }

    #[tool(
        name = "disk_footprint",
        description = "Where development data sits on this machine's disk: free space, then \
                       package caches, Xcode and simulators, Android, toolchains, test \
                       browsers, editor caches, local AI models, container disks, project build \
                       output, and old installers, by group and by target, each `safe` (caches \
                       re-created on demand), `review`, or `elsewhere` (cleaned by its owner's \
                       command or app). Measures the disk, which can take several seconds; one scan runs at \
                       a time and a result under a minute old is reused. \
                       Call it when a build fails for lack of space or before suggesting a \
                       cleanup. Pass group to narrow it, top for more targets. Read-only: it \
                       never cleans; the user does that in Yardmaster -> Reclaim.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn disk_footprint(
        &self,
        Parameters(args): Parameters<disk::DiskArgs>,
    ) -> ToolResult<disk::DiskOutput> {
        let group = args
            .group
            .as_deref()
            .filter(|g| !g.trim().is_empty())
            .map(disk::parse_group)
            .transpose()
            .map_err(|e| ErrorData::invalid_params(e, None))?;
        let out = tokio::task::spawn_blocking(move || {
            // One scan at a time in this process; a result under a minute old is reused.
            static GATE: disk::ScanGate = disk::ScanGate::new();
            let app = Self::load_config().app;
            let report = GATE.get(group, now_ms, || {
                let env = yardmaster_agents::reclaim::reclaim_env(&app)?;
                let targets = yardmaster_space::catalog(&env);
                let only = group.map(|g| {
                    targets
                        .iter()
                        .filter(|t| t.group == g)
                        .map(|t| t.id.to_owned())
                        .collect()
                });
                Some(yardmaster_space::scan(
                    &targets,
                    &env,
                    &yardmaster_space::ScanOptions { only, threads: 0 },
                ))
            })?;
            Ok::<_, disk::ScanBusy>(report.map(|r| disk::disk_output(&r, args.top, now_ms())))
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?
        .map_err(|busy| ErrorData::internal_error(busy.to_string(), None))?
        .ok_or_else(|| ErrorData::internal_error("no home directory known", None))?;
        Ok(Json(out))
    }

    #[tool(
        name = "spotlight_status",
        description = "Which development folders Spotlight indexes (items held per folder, \
                       build output, dependencies, editor and agent data, caches) and which \
                       Yardmaster keeps out through Spotlight's privacy list, with the \
                       user's own entries and the folders still waiting to be applied. \
                       macOS only. Counts items with Spotlight's own query, which can take \
                       several seconds. Read-only: it never changes the privacy list; the \
                       user does that in Yardmaster -> Spotlight or with `yardmaster spotlight`.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn spotlight_status(&self) -> ToolResult<spotlight::SpotlightOutput> {
        let out = tokio::task::spawn_blocking(|| {
            let settings = Self::load_config().app.spotlight;
            spotlight::status(yardmaster_core::config::data_dir().as_deref(), &settings)
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Json(out))
    }

    #[tool(
        name = "get_limits",
        description = "Every tool's last plan-limit readings on this machine (Claude Code, Codex, \
                       Cursor, Gemini): used percent per window (5-hour, weekly, ...), when it \
                       resets, the plan, and free resets. Read from local files only, no network \
                       and no credentials. `stale` means the reading is over an hour old or a \
                       window has reset since (`reset_since`), so the percentage is out of date. \
                       Call it before starting a long or expensive task to see how much room is \
                       left. Read-only.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn get_limits(&self) -> ToolResult<checks::AllLimitsOutput> {
        let out = tokio::task::spawn_blocking(|| checks::limits_report(&stored_limits(), now_ms()))
            .await
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Json(out))
    }

    #[tool(
        name = "search_history",
        description = "Full-text search over the user's stored agent sessions (Claude Code, \
                       Codex, Gemini CLI, OpenCode, ...): prompts and replies, not tool output. \
                       Call it to find how something was done in an earlier session, or why a \
                       decision was made. Returns the newest matching sessions with redacted \
                       snippets (at most 3 each); pass the session_id on to audit_session. Query \
                       of at least 2 characters; default 10 sessions, at most 30. Filter by agent \
                       or project folder. The current session can match its own query. Read-only.",
        annotations(read_only_hint = true, idempotent_hint = true)
    )]
    async fn search_history(
        &self,
        Parameters(args): Parameters<checks::HistoryArgs>,
    ) -> ToolResult<checks::HistoryOutput> {
        let query = args.query.trim().to_owned();
        let query_chars = query.chars().count();
        if query_chars < checks::HISTORY_MIN_QUERY {
            return Err(ErrorData::invalid_params(
                format!(
                    "give at least {} characters to search for",
                    checks::HISTORY_MIN_QUERY
                ),
                None,
            ));
        }
        if query_chars > checks::HISTORY_MAX_QUERY {
            return Err(ErrorData::invalid_params(
                format!(
                    "query is too long (at most {} characters)",
                    checks::HISTORY_MAX_QUERY
                ),
                None,
            ));
        }
        let agent = parse_agent(args.agent.as_deref())?;
        let project = args
            .project
            .filter(|p| !p.is_empty())
            .map(std::path::PathBuf::from);
        let limit = checks::history_limit(args.limit);
        let out = tokio::task::spawn_blocking(move || {
            let mut scan = yardmaster_agents::scan_all();
            scan.sessions.retain(|s| {
                agent.as_ref().is_none_or(|a| s.agent == *a)
                    && project
                        .as_ref()
                        .is_none_or(|p| s.cwd.as_ref().is_some_and(|c| c.starts_with(p)))
            });
            let result = yardmaster_agents::search(
                &scan.sessions,
                &query,
                yardmaster_agents::SearchOptions {
                    limit,
                    snippets: checks::HISTORY_SNIPPETS,
                },
            );
            checks::history_output(&scan.sessions, &result, &query)
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        Ok(Json(out))
    }

    #[tool(
        name = "wait_for_port",
        description = "Block until a TCP port is listening (default) or free (until_free=true), \
                       polling every 250 ms. Use after starting a dev server or after kill_port. \
                       Default timeout 30 s, max 300 s.",
        annotations(read_only_hint = true)
    )]
    async fn wait_for_port(
        &self,
        Parameters(args): Parameters<WaitArgs>,
    ) -> ToolResult<WaitOutput> {
        if args.port == 0 {
            return Err(ErrorData::invalid_params(
                "`port` must be between 1 and 65535",
                None,
            ));
        }
        let timeout =
            Duration::from_millis(args.timeout_ms.unwrap_or(DEFAULT_WAIT_MS).min(MAX_WAIT_MS));
        let started = Instant::now();
        let config = Self::load_config_async().await?;
        loop {
            let snapshot = self.snapshot().await?;
            let listener = snapshot.tcp(args.port);
            let satisfied = listener.is_some() != args.until_free;
            if satisfied || started.elapsed() >= timeout {
                return Ok(Json(WaitOutput {
                    port: args.port,
                    satisfied,
                    waited_ms: elapsed_ms(started),
                    listener: listener.map(|e| PortSummary::from_entry(e, &config)),
                }));
            }
            tokio::time::sleep(WAIT_POLL).await;
        }
    }
}

// The macro generates `async fn` trait methods without awaits; that is rmcp's shape.
#[allow(clippy::unused_async_trait_impl)]
#[tool_handler(router = self.tool_router)]
impl ServerHandler for YardmasterServer {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("yardmaster", env!("CARGO_PKG_VERSION")));
        info.instructions = Some(INSTRUCTIONS.into());
        info
    }
}

/// Top projects and sessions an agent gets back; the full lists are in the CLI and app.
const USAGE_TOP: usize = 10;

fn usage_output(
    report: &yardmaster_agents::UsageReport,
    claude: Option<&yardmaster_agents::RateLimits>,
    now_ms: u64,
) -> UsageOutput {
    let buckets = |groups: &[yardmaster_agents::GroupUsage], limit: usize| {
        groups
            .iter()
            .take(limit)
            .map(|g| UsageBucket {
                key: g.key.clone(),
                tokens: g.tokens.total(),
                sessions: g.sessions,
            })
            .collect()
    };
    let t = &report.total;
    UsageOutput {
        from: report.from.clone(),
        to: report.to.clone(),
        total: TokenSplit {
            total: t.total(),
            input: t.input,
            cache_read: t.cache_read,
            cache_write: t.cache_write,
            output: t.output,
        },
        sessions: report.session_count,
        days: report
            .days
            .iter()
            .map(|d| UsageBucket {
                key: d.date.clone(),
                tokens: d.tokens.total(),
                sessions: d.sessions,
            })
            .collect(),
        agents: buckets(&report.agents, usize::MAX),
        projects: buckets(&report.projects, USAGE_TOP),
        models: buckets(&report.models, usize::MAX),
        providers: buckets(&report.providers, usize::MAX),
        top_sessions: report
            .sessions
            .iter()
            .take(USAGE_TOP)
            .map(|s| SessionTokens {
                agent: s.agent.label(),
                id: s.id.clone(),
                cwd: s.cwd.as_deref().map(|c| c.display().to_string()),
                tokens: s.tokens.total(),
            })
            .collect(),
        codex_limits: report
            .rate_limits
            .as_ref()
            .map(|r| limits_output(r, now_ms)),
        claude_limits: claude.map(|r| limits_output(r, now_ms)),
        untracked: report
            .untracked
            .iter()
            .map(|u| UntrackedOutput {
                agent: u.label.clone(),
                sessions: u.sessions,
            })
            .collect(),
    }
}

fn limits_output(r: &yardmaster_agents::RateLimits, now_ms: u64) -> LimitsOutput {
    use yardmaster_agents::usage::{ms_rfc3339, window_label};
    LimitsOutput {
        as_of: ms_rfc3339(r.at_ms),
        plan: r.plan.clone(),
        windows: r
            .windows
            .iter()
            .map(|w| WindowOutput {
                window: window_label(w.window_minutes),
                used_percent: w.used_percent,
                resets_at: w.resets_at_ms.map(ms_rfc3339),
                reset_since: w.resets_at_ms.is_some_and(|at| at <= now_ms),
                scope: w.scope.clone(),
            })
            .collect(),
    }
}

/// The agent a tool's `agent` argument names (`None` for no filter).
fn parse_agent(name: Option<&str>) -> Result<Option<yardmaster_core::Agent>, ErrorData> {
    use yardmaster_core::Agent;
    let Some(raw) = name else {
        return Ok(None);
    };
    let normalized = raw.trim().to_ascii_lowercase();
    Ok(match normalized.as_str() {
        "" => None,
        "claude" | "claude-code" => Some(Agent::ClaudeCode),
        "codex" => Some(Agent::Codex),
        "gemini" | "gemini-cli" => Some(Agent::GeminiCli),
        "opencode" | "open-code" => Some(Agent::OpenCode),
        "cursor" => Some(Agent::Cursor),
        "antigravity" => Some(Agent::Antigravity),
        "pi" => Some(Agent::Pi),
        "qwen" | "qwen-code" => Some(Agent::QwenCode),
        "kimi" | "kimi-code" => Some(Agent::KimiCode),
        _ => {
            return Err(ErrorData::invalid_params(
                format!(
                    "unknown agent `{raw}`; use `claude`, `codex`, `gemini`, `opencode`, `cursor`, `antigravity`, `pi`, `qwen`, or `kimi`"
                ),
                None,
            ))
        }
    })
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn mb(bytes: u64) -> u64 {
    bytes / (1024 * 1024)
}

/// The session whose tree contains `me`, plus leftovers under its working directory.
fn footprint_output(scan: &yardmaster_agents::LiveScan, me: u32) -> FootprintOutput {
    let Some(session) = scan
        .sessions
        .iter()
        .find(|s| s.footprint.pids.contains(&me))
    else {
        return FootprintOutput {
            found: false,
            agent: None,
            session_id: None,
            agent_pid: None,
            processes: 0,
            memory_mb: 0,
            ports: Vec::new(),
            children: Vec::new(),
            detached: Vec::new(),
            left_in_this_project: Vec::new(),
            hint: "No running agent session launched this MCP server.".into(),
        };
    };
    let left: Vec<LeftoverOutput> = scan
        .leftovers
        .iter()
        .filter(|l| match (&session.cwd, &l.cwd) {
            (Some(project), Some(cwd)) => cwd.starts_with(project),
            _ => false,
        })
        .map(|l| LeftoverOutput {
            pid: l.process.pid,
            command: l.command.clone(),
            ports: l.footprint.ports.clone(),
            memory_mb: mb(l.footprint.memory_bytes),
            reason: match l.reason {
                yardmaster_agents::LeftoverReason::SessionEnded => "session_ended".into(),
                yardmaster_agents::LeftoverReason::SessionUnknown => "session_unknown".into(),
            },
        })
        .collect();
    let mut hint = if session.footprint.ports.is_empty() {
        "Your session holds no listening ports.".to_owned()
    } else {
        format!(
            "Your session holds ports {}; stop the servers you no longer need with kill_port.",
            session
                .footprint
                .ports
                .iter()
                .map(u16::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    if !left.is_empty() {
        hint.push_str(
            " Earlier sessions left processes in this project; tell the user, who can run \
             `yardmaster sweep` or use the app.",
        );
    }
    FootprintOutput {
        found: true,
        agent: Some(session.agent.label()),
        session_id: session.session_id.clone(),
        agent_pid: Some(session.pid),
        processes: session.footprint.pids.len(),
        memory_mb: mb(session.footprint.memory_bytes),
        ports: session.footprint.ports.clone(),
        children: session.footprint.children.clone(),
        detached: session
            .detached
            .iter()
            .map(|d| ProcessOutput {
                pid: d.pid,
                name: d.name.clone(),
            })
            .collect(),
        left_in_this_project: left,
        hint,
    }
}

/// Most actions an `audit_session` call returns.
const AUDIT_MAX_ACTIONS: usize = 500;
/// Most distinct commands an `audit_session` call returns.
const AUDIT_MAX_COMMANDS: usize = 200;
/// Most distinct files written an `audit_session` call returns.
const AUDIT_MAX_FILES_WRITTEN: usize = 500;
/// Most items per section a `get_config` call returns.
const CONFIG_MAX_ITEMS: usize = 500;
/// Hint when the calling session cannot be identified.
const NO_OWN_SESSION: &str = "No running agent session launched this MCP server; pass session_id.";

/// Mask credentials and strip control characters from text returned over MCP.
fn clean_secret(text: &str) -> String {
    // Mask first, with control characters turned into spaces: `strip_control` deletes a
    // newline, and `"note\nghp_…"` then reads as one word to the detector.
    let spaced = yardmaster_core::redact::control_to_space(text);
    yardmaster_core::redact::strip_control(&yardmaster_agents::hygiene::mask_secrets(&spaced))
}

/// Mask credentials in a `/`-separated path or URL path segment by segment as well as as
/// a whole (`mask_secrets` does not split on `/`).
fn clean_path_segments(text: &str) -> String {
    let masked = clean_secret(text);
    masked
        .split('/')
        .map(clean_secret)
        .collect::<Vec<_>>()
        .join("/")
}

/// The parts of a session an audit reports.
struct SessionMeta {
    agent: String,
    id: String,
    cwd: Option<String>,
}

fn not_found(hint: &str) -> AuditOutput {
    AuditOutput {
        hint: hint.into(),
        ..AuditOutput::default()
    }
}

fn audit_output(
    session: SessionMeta,
    audit: &yardmaster_agents::hygiene::Audit,
    risky_only: bool,
) -> AuditOutput {
    let selected: Vec<&yardmaster_agents::hygiene::Action> = audit
        .actions
        .iter()
        .filter(|a| !risky_only || !a.risks.is_empty())
        .collect();
    let truncated = selected.len() > AUDIT_MAX_ACTIONS
        || audit.commands.len() > AUDIT_MAX_COMMANDS
        || audit.files_written.len() > AUDIT_MAX_FILES_WRITTEN;
    let c = &audit.counts;
    AuditOutput {
        found: true,
        agent: Some(session.agent),
        session_id: Some(session.id),
        cwd: session.cwd,
        actions: selected
            .into_iter()
            .take(AUDIT_MAX_ACTIONS)
            .map(|a| AuditAction {
                index: a.index,
                at: a.at.clone(),
                kind: a.kind.label().into(),
                tool: a.tool.clone(),
                // Per segment as well as whole: a credential embedded in a written
                // file name is masked in `files_written` and must be here too.
                target: a.detail.as_deref().map(clean_path_segments),
                risks: a.risks.iter().map(|r| r.label().into()).collect(),
            })
            .collect(),
        truncated,
        commands: audit
            .commands
            .iter()
            .take(AUDIT_MAX_COMMANDS)
            .map(|k| AuditCommand {
                text: clean_secret(&k.text),
                count: k.count,
            })
            .collect(),
        files_written: audit
            .files_written
            .iter()
            .take(AUDIT_MAX_FILES_WRITTEN)
            .map(|f| clean_path_segments(f))
            .collect(),
        counts: Some(AuditCounts {
            commands: c.commands,
            writes: c.writes,
            reads: c.reads,
            fetches: c.fetches,
            searches: c.searches,
            other: c.other,
            risky: c.risky,
        }),
        hint: if c.risky > 0 {
            format!(
                "{} action(s) carry risk flags; tell the user about them.",
                c.risky
            )
        } else {
            "No risk flags.".into()
        },
    }
}

/// Which section of the inventory a `get_config` call wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    All,
    Mcp,
    Skills,
    Rules,
    Hooks,
    Permissions,
    Findings,
}

impl Section {
    fn parse(what: Option<&str>) -> Result<Self, String> {
        let Some(raw) = what else {
            return Ok(Self::All);
        };
        let normalized = raw.trim().to_ascii_lowercase();
        Ok(match normalized.as_str() {
            "" | "all" => Self::All,
            "mcp" => Self::Mcp,
            "skills" => Self::Skills,
            "rules" => Self::Rules,
            "hooks" => Self::Hooks,
            "permissions" => Self::Permissions,
            "findings" => Self::Findings,
            _ => {
                return Err(format!(
                    "unknown section `{raw}`; use mcp, skills, rules, hooks, permissions, findings, or all"
                ))
            }
        })
    }

    fn includes(self, section: Self) -> bool {
        self == Self::All || self == section
    }
}

/// Keep the problems of the files still in view: the canonical copy's and those of the
/// installs that survived a filter.
fn retain_problems(skill: &mut yardmaster_agents::config::Skill) {
    let canonical = skill.canonical.clone();
    let installs: Vec<std::path::PathBuf> = skill.installs.iter().map(|i| i.path.clone()).collect();
    skill.problems.retain(|p| {
        canonical.as_ref().is_some_and(|c| p.path.starts_with(c))
            || installs.iter().any(|i| p.path.starts_with(i))
    });
}

/// Keep user-level items and those of `dir` (or below it).
fn filter_project(inv: &mut yardmaster_agents::Inventory, dir: &std::path::Path) {
    let canonical = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let keep = |p: Option<&std::path::PathBuf>| {
        p.is_none_or(|p| p.starts_with(dir) || p.starts_with(&canonical))
    };
    inv.projects.retain(|p| keep(Some(p)));
    inv.mcp.retain(|m| keep(m.project.as_ref()));
    for skill in &mut inv.skills {
        skill.installs.retain(|i| keep(i.project.as_ref()));
        retain_problems(skill);
    }
    inv.skills
        .retain(|s| !s.installs.is_empty() || s.canonical.is_some());
    inv.rules.retain(|r| keep(r.project.as_ref()));
    inv.drift.retain(|d| keep(d.project.as_ref()));
    inv.hooks.retain(|h| keep(h.project.as_ref()));
    inv.permissions.retain(|p| keep(p.project.as_ref()));
    inv.findings.retain(|f| keep(f.project.as_ref()));
    inv.remove_lines.retain(|r| keep(r.project.as_ref()));
    inv.sources.retain(|s| keep(s.project.as_ref()));
    inv.budgets.retain(|b| keep(Some(&b.project)));
}

/// The folders to look at besides the ones the agents list: the server's own working
/// directory (usually the calling agent's project) and `project`.
fn cwd_hints(project: Option<&Path>) -> Vec<std::path::PathBuf> {
    project
        .map(Path::to_path_buf)
        .into_iter()
        .chain(std::env::current_dir().ok())
        .collect()
}

/// The inventory of what the agents load, narrowed to `project` when given. `None` when
/// no home directory is known.
fn inventory_here(project: Option<&Path>) -> Option<yardmaster_agents::Inventory> {
    let roots = yardmaster_agents::ConfigRoots::detect()?;
    let mut inv = yardmaster_agents::inventory(&roots, &cwd_hints(project));
    if let Some(dir) = project {
        filter_project(&mut inv, dir);
    }
    Some(inv)
}

/// Every plan-limit reading already on disk (no network).
fn stored_limits() -> Vec<yardmaster_agents::AgentLimits> {
    let codex = yardmaster_agents::ConfigRoots::detect().and_then(|r| r.codex);
    let data = yardmaster_core::config::data_dir();
    yardmaster_agents::all_limits(codex.as_deref(), data.as_deref())
}

/// The `check_secrets` scan for `scope` (`config` or `session`); `None` without a home
/// directory. Also returns the raw `SecretReport` when a scan ran so `since_last` can
/// count new credentials before truncation.
fn secrets_for(
    scope: &str,
    wanted: Option<String>,
    protected: Vec<String>,
    snapshot: Option<&Snapshot>,
) -> Option<(
    checks::SecretsOutput,
    Option<yardmaster_agents::hygiene::SecretReport>,
)> {
    use yardmaster_agents::hygiene::{scan_secrets, SecretOptions};
    if scope == "config" {
        let roots = yardmaster_agents::ConfigRoots::detect()?;
        let inv = yardmaster_agents::inventory(&roots, &cwd_hints(None));
        let files = inv.sources.iter().map(|s| s.path.clone()).collect();
        let report = scan_secrets(
            &[],
            &SecretOptions {
                files,
                ..SecretOptions::default()
            },
        );
        let out = checks::secrets_output("config", None, &report);
        return Some((out, Some(report)));
    }
    let id = match wanted {
        Some(id) => id,
        None => match own_session_id(protected, snapshot) {
            Some(id) => id,
            None => return Some((checks::secrets_not_found(NO_OWN_SESSION), None)),
        },
    };
    let scan = yardmaster_agents::scan_all();
    let session = match checks::pick_session(&scan.sessions, &id) {
        Ok(s) => s,
        Err(hint) => return Some((checks::secrets_not_found(&hint), None)),
    };
    let report = scan_secrets(std::slice::from_ref(session), &SecretOptions::default());
    let out = checks::secrets_output(
        "session",
        Some((session.agent.label(), session.id.clone())),
        &report,
    );
    Some((out, Some(report)))
}

fn own_session_id(protected: Vec<String>, snapshot: Option<&Snapshot>) -> Option<String> {
    let mut scanner = yardmaster_agents::LiveScanner::new();
    scanner.set_protected(protected);
    let live = scanner.scan(snapshot);
    let me = std::process::id();
    live.sessions
        .iter()
        .find(|s| s.footprint.pids.contains(&me))
        .and_then(|s| s.session_id.clone())
}

/// One tool the server offers, for the app's and the CLI's tool list.
#[derive(Debug, Clone, Serialize)]
pub struct ToolInfo {
    /// The tool's name, as agents call it.
    pub name: String,
    /// The first sentence of its description.
    pub summary: String,
    /// It only reads.
    pub read_only: bool,
    /// It can stop a process or otherwise destroy something.
    pub destructive: bool,
}

/// Tools in the order clients show them: ports, then the agent-setup checks, then usage.
const TOOL_ORDER: [&str; 17] = [
    "list_ports",
    "whois",
    "get_free_port",
    "wait_for_port",
    "kill_port",
    "my_footprint",
    "doctor",
    "get_config",
    "check_secrets",
    "check_rules",
    "check_skills",
    "audit_session",
    "get_usage",
    "get_limits",
    "disk_footprint",
    "spotlight_status",
    "search_history",
];

/// The first sentence of `text` (up to a period followed by a space, ignoring `e.g.`).
fn first_sentence(text: &str) -> String {
    let text = text.trim();
    for (i, _) in text.match_indices(". ") {
        let head = &text[..i];
        if !(head.ends_with("e.g") || head.ends_with("i.e")) {
            return text[..=i].to_owned();
        }
    }
    text.to_owned()
}

/// Every tool the server offers when nothing is turned off, built from the router itself
/// so it cannot drift from `tools/list`.
#[must_use]
pub fn tool_catalog() -> Vec<ToolInfo> {
    let mut tools = YardmasterServer::tool_router().list_all();
    tools.sort_by_key(|t| {
        let rank = TOOL_ORDER
            .iter()
            .position(|n| *n == t.name)
            .unwrap_or(usize::MAX);
        (rank, t.name.to_string())
    });
    tools
        .into_iter()
        .map(|t| {
            let annotations = t.annotations.as_ref();
            ToolInfo {
                name: t.name.to_string(),
                summary: first_sentence(t.description.as_deref().unwrap_or_default()),
                read_only: annotations.and_then(|a| a.read_only_hint).unwrap_or(false),
                destructive: annotations
                    .and_then(|a| a.destructive_hint)
                    .unwrap_or(false),
            }
        })
        .collect()
}

fn path_str(p: &std::path::Path) -> String {
    p.display().to_string()
}

fn opt_path(p: Option<&std::path::PathBuf>) -> Option<String> {
    p.map(|p| path_str(p))
}

/// Transport without arguments or query strings, which can carry credentials.
fn transport_label(t: &yardmaster_agents::config::Transport) -> String {
    use yardmaster_agents::config::Transport;
    let bare = |url: &str| {
        let no_query = url.split(['?', '#']).next().unwrap_or(url);
        let stripped = match no_query.split_once("://") {
            Some((scheme, rest)) => {
                // Strip userinfo (`user:pass@`) when there is one. The delimiter is an
                // `@` that does not sit at the edge of a path segment (`github.com/@org`
                // has no userinfo), preferring one whose following segment looks like a
                // host, because a base64 password may itself contain `/`
                // (`user:pa/ss@host.example.com`). Falling back to the last valid `@`
                // over-masks, which is the safe side here.
                let candidates: Vec<usize> = rest
                    .match_indices('@')
                    .map(|(i, _)| i)
                    .filter(|&i| {
                        let next = rest.as_bytes().get(i + 1).copied();
                        let prev = rest.as_bytes().get(i.wrapping_sub(1)).copied();
                        next.is_some_and(|b| b != b'/') && prev.is_some_and(|b| b != b'/')
                    })
                    .collect();
                let host_like = |from: usize| {
                    let tail = &rest[from..];
                    let segment = tail.split('/').next().unwrap_or(tail);
                    segment.contains('.')
                };
                let delimiter = candidates
                    .iter()
                    .rev()
                    .find(|&&at| host_like(at + 1))
                    .or(candidates.last());
                let tail = delimiter.map_or(rest, |&at| &rest[at + 1..]);
                let (host, path) = match tail.find('/') {
                    Some(i) => (&tail[..i], &tail[i..]),
                    None => (tail, ""),
                };
                let masked_path = clean_path_segments(path);
                format!("{scheme}://{host}{masked_path}")
            }
            None => clean_path_segments(no_query),
        };
        clean_secret(&stripped)
    };
    match t {
        Transport::Stdio { command, .. } => format!("stdio {}", clean_secret(command)),
        Transport::Http { url } => format!("http {}", bare(url)),
        Transport::Sse { url } => format!("sse {}", bare(url)),
        Transport::Unknown => "unknown".into(),
    }
}

fn mcp_out(inv: &yardmaster_agents::Inventory) -> Vec<ConfigMcp> {
    inv.mcp_groups()
        .iter()
        .take(CONFIG_MAX_ITEMS)
        .map(|g| {
            let members: Vec<&yardmaster_agents::config::McpServer> =
                g.members.iter().filter_map(|&i| inv.mcp.get(i)).collect();
            ConfigMcp {
                name: g.name.clone(),
                agents: g.agents.iter().map(yardmaster_core::Agent::label).collect(),
                transport: members
                    .first()
                    .map(|m| transport_label(&m.transport))
                    .unwrap_or_default(),
                enabled: members.iter().any(|m| m.enabled),
                has_secrets: members.iter().any(|m| m.has_secrets),
                entries: members
                    .iter()
                    .map(|m| ConfigMcpEntry {
                        agent: m.agent.label(),
                        scope: m.scope.label().into(),
                        project: opt_path(m.project.as_ref()),
                        source: path_str(&m.source),
                    })
                    .collect(),
            }
        })
        .collect()
}

fn skills_out(inv: &yardmaster_agents::Inventory) -> Vec<ConfigSkill> {
    use yardmaster_agents::config::SkillLink;
    inv.skills
        .iter()
        .take(CONFIG_MAX_ITEMS)
        .map(|s| ConfigSkill {
            name: s.name.clone(),
            description: s.description.as_deref().map(clean_secret),
            canonical: opt_path(s.canonical.as_ref()),
            stale: s.installs.iter().any(|i| i.in_sync == Some(false)),
            installs: s
                .installs
                .iter()
                .map(|i| ConfigSkillInstall {
                    agent: i.agent.label(),
                    scope: i.scope.label().into(),
                    project: opt_path(i.project.as_ref()),
                    path: path_str(&i.path),
                    link: match i.link {
                        SkillLink::Link => "link",
                        SkillLink::Copy => "copy",
                        SkillLink::Native => "native",
                    }
                    .into(),
                    in_sync: i.in_sync,
                })
                .collect(),
        })
        .collect()
}

fn rules_and_drift_out(inv: &yardmaster_agents::Inventory) -> (Vec<ConfigRule>, Vec<ConfigDrift>) {
    use yardmaster_agents::config::DriftState;
    let rules = inv
        .rules
        .iter()
        .take(CONFIG_MAX_ITEMS)
        .map(|r| ConfigRule {
            kind: r.kind.label().into(),
            readers: r
                .readers
                .iter()
                .map(yardmaster_core::Agent::label)
                .collect(),
            scope: r.scope.label().into(),
            project: opt_path(r.project.as_ref()),
            path: path_str(&r.path),
            lines: r.lines,
        })
        .collect();
    let drift = inv
        .drift
        .iter()
        .take(CONFIG_MAX_ITEMS)
        .map(|d| ConfigDrift {
            project: opt_path(d.project.as_ref()),
            left: path_str(&d.left),
            right: path_str(&d.right),
            state: match d.state {
                DriftState::Same => "same",
                DriftState::Linked => "linked",
                DriftState::Imported => "imported",
                DriftState::Different => "different",
            }
            .into(),
        })
        .collect();
    (rules, drift)
}

fn config_output(inv: &yardmaster_agents::Inventory, want: Section) -> ConfigOutput {
    use yardmaster_agents::config::Severity;
    let mut out = ConfigOutput {
        notes: inv
            .notes
            .iter()
            .take(CONFIG_MAX_ITEMS)
            .map(|n| clean_secret(n))
            .collect(),
        ..ConfigOutput::default()
    };
    if want.includes(Section::Mcp) {
        out.mcp = mcp_out(inv);
    }
    if want.includes(Section::Skills) {
        out.skills = skills_out(inv);
    }
    if want.includes(Section::Rules) {
        let (rules, drift) = rules_and_drift_out(inv);
        out.rules = rules;
        out.drift = drift;
    }
    if want.includes(Section::Hooks) {
        out.hooks = inv
            .hooks
            .iter()
            .take(CONFIG_MAX_ITEMS)
            .map(|h| ConfigHook {
                agent: h.agent.label(),
                scope: h.scope.label().into(),
                project: opt_path(h.project.as_ref()),
                event: h.event.clone(),
                matcher: h.matcher.clone(),
                kind: h.kind.clone(),
                command: h.command.as_deref().map(clean_secret),
                source: path_str(&h.source),
            })
            .collect();
    }
    if want.includes(Section::Permissions) {
        out.permissions = inv
            .permissions
            .iter()
            .take(CONFIG_MAX_ITEMS)
            .map(|p| ConfigPermission {
                agent: p.agent.label(),
                scope: p.scope.label().into(),
                project: opt_path(p.project.as_ref()),
                setting: p.setting.clone(),
                values: p.values.iter().map(|v| clean_secret(v)).collect(),
                source: path_str(&p.source),
            })
            .collect();
    }
    if want.includes(Section::Findings) {
        out.findings = inv
            .findings
            .iter()
            .take(CONFIG_MAX_ITEMS)
            .map(|f| ConfigFinding {
                severity: match f.severity {
                    Severity::Warn => "warn",
                    Severity::Info => "info",
                }
                .into(),
                code: f.code.label().into(),
                agent: f.agent.as_ref().map(yardmaster_core::Agent::label),
                project: opt_path(f.project.as_ref()),
                source: path_str(&f.source),
                message: clean_secret(&f.message),
            })
            .collect();
    }
    out
}

fn probe_output(probe: PortProbe) -> ProbeOutput {
    match probe {
        PortProbe::Free => ProbeOutput {
            state: "free".into(),
            error: None,
            hint: None,
        },
        PortProbe::Bound { error, hint } => ProbeOutput {
            state: "bound".into(),
            error: Some(error),
            hint: Some(hint),
        },
    }
}

fn refused(target: &PortEntry, refusal: &Refusal) -> KillOutput {
    KillOutput {
        port: target.port,
        pid: Some(target.pid),
        process: Some(target.process_name.clone()),
        outcome: "refused".into(),
        detail: Some(refusal.describe()),
        port_free: false,
        supervisor_hint: None,
        elapsed_ms: 0,
    }
}

fn kill_output(report: &yardmaster_core::KillReport) -> KillOutput {
    let (outcome, detail) = match &report.outcome {
        KillOutcome::AlreadyGone => ("already_gone", None),
        KillOutcome::Terminated => ("terminated", None),
        KillOutcome::Forced => ("forced", None),
        KillOutcome::StillRunning => (
            "still_running",
            Some("the process ignored the graceful stop; call again with force=true if the user agrees".to_string()),
        ),
        KillOutcome::PermissionDenied => ("permission_denied", None),
        KillOutcome::Refused { reason } => ("refused", Some(reason.describe())),
    };
    KillOutput {
        port: report.port,
        pid: Some(report.pid),
        process: Some(report.process_name.clone()),
        outcome: outcome.into(),
        detail,
        port_free: report.port_free,
        supervisor_hint: report.supervisor_hint.clone(),
        elapsed_ms: report.elapsed_ms,
    }
}

#[allow(clippy::cast_possible_truncation)] // waits are capped at five minutes
fn elapsed_ms(since: Instant) -> u64 {
    since.elapsed().as_millis() as u64
}

/// Serve over stdin/stdout until the client disconnects.
///
/// # Errors
///
/// Returns the transport or initialization error.
pub async fn serve_stdio() -> anyhow::Result<()> {
    let server = tokio::task::spawn_blocking(YardmasterServer::new).await?;
    let service = server.serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use yardmaster_agents::{
        Footprint, Leftover, LeftoverReason, LiveScan, LiveSession, LiveStatus,
    };
    use yardmaster_core::{Agent, ProcessTarget};

    use super::*;

    fn fp(pids: Vec<u32>, ports: Vec<u16>) -> Footprint {
        Footprint {
            pids,
            memory_bytes: 64 * 1024 * 1024,
            cpu_percent: 0.0,
            ports,
            children: vec!["node".into()],
        }
    }

    fn leftover(pid: u32, cwd: &str) -> Leftover {
        Leftover {
            agent: Agent::ClaudeCode,
            session_id: None,
            reason: LeftoverReason::SessionEnded,
            process: ProcessTarget {
                pid,
                ..ProcessTarget::default()
            },
            command: "node server.js".into(),
            cwd: Some(PathBuf::from(cwd)),
            footprint: fp(vec![pid], vec![3000]),
            protected: None,
        }
    }

    #[test]
    fn footprint_finds_the_calling_session_and_its_project_leftovers() {
        let scan = LiveScan {
            sessions: vec![LiveSession {
                agent: Agent::ClaudeCode,
                pid: 100,
                session_id: Some("s1".into()),
                title: None,
                cwd: Some(PathBuf::from("/work/web")),
                status: LiveStatus::Working,
                status_since_ms: None,
                started_at_ms: None,
                entrypoint: None,
                transcript: None,
                process: ProcessTarget::default(),
                detached: vec![ProcessTarget {
                    pid: 300,
                    name: "vite".into(),
                    ..ProcessTarget::default()
                }],
                terminal: None,
                worktree: None,
                footprint: fp(vec![100, 101, 300], vec![5173]),
            }],
            leftovers: vec![leftover(400, "/work/web/admin"), leftover(500, "/work/api")],
            taken_at_ms: 0,
        };
        let out = footprint_output(&scan, 101);
        assert!(out.found);
        assert_eq!(out.agent_pid, Some(100));
        assert_eq!(out.processes, 3);
        assert_eq!(out.memory_mb, 64);
        assert_eq!(out.ports, vec![5173]);
        assert_eq!(out.detached[0].name, "vite");
        assert_eq!(out.left_in_this_project.len(), 1);
        assert_eq!(out.left_in_this_project[0].pid, 400);
        assert!(out.hint.contains("5173") && out.hint.contains("yardmaster sweep"));

        let none = footprint_output(&scan, 999);
        assert!(!none.found);
    }

    #[test]
    fn usage_is_flattened_and_stale_limits_are_flagged() {
        use yardmaster_agents::{
            GroupUsage, RateLimits, RateWindow, SessionUsage, TokenTotals, UntrackedAgent,
            UsageReport,
        };
        let tokens = TokenTotals {
            input: 1,
            cache_read: 2,
            cache_write: 3,
            output: 4,
            reasoning: 1,
        };
        let group = |key: &str| GroupUsage {
            key: key.into(),
            tokens,
            sessions: 1,
            agents: Vec::new(),
        };
        let session = |id: &str| SessionUsage {
            index: 0,
            agent: Agent::Codex,
            id: id.into(),
            cwd: Some(PathBuf::from("/w/app")),
            tokens,
            last_ms: 0,
        };
        let window = |resets_at_ms| RateWindow {
            used_percent: 40.0,
            window_minutes: Some(300),
            resets_at_ms: Some(resets_at_ms),
            scope: None,
        };
        let report = UsageReport {
            from: Some("2026-10-01".into()),
            to: "2026-10-03".into(),
            total: tokens,
            session_count: 12,
            days: Vec::new(),
            agents: vec![group("Codex")],
            projects: (0..12).map(|i| group(&format!("/w/{i}"))).collect(),
            models: vec![group("")],
            providers: vec![group("DeepSeek")],
            sessions: (0..12).map(|i| session(&i.to_string())).collect(),
            rate_limits: Some(RateLimits {
                at_ms: 1_000,
                plan: Some("plus".into()),
                windows: vec![window(5_000), window(50_000)],
                source: None,
                resets: None,
            }),
            untracked: vec![UntrackedAgent {
                agent: Agent::Cursor,
                label: "Cursor".into(),
                sessions: 2,
            }],
        };
        let claude = RateLimits {
            at_ms: 2_000,
            plan: None,
            windows: vec![window(50_000)],
            source: None,
            resets: None,
        };
        let out = usage_output(&report, Some(&claude), 10_000);
        assert_eq!(out.claude_limits.unwrap().windows[0].window, "5-hour");
        assert!(usage_output(&report, None, 10_000).claude_limits.is_none());
        assert_eq!(out.total.total, 10);
        assert_eq!(out.untracked[0].agent, "Cursor");
        assert_eq!(out.untracked[0].sessions, 2);
        assert_eq!(out.providers[0].key, "DeepSeek");
        assert_eq!(out.projects.len(), USAGE_TOP);
        assert_eq!(out.top_sessions.len(), USAGE_TOP);
        assert_eq!(out.top_sessions[0].cwd.as_deref(), Some("/w/app"));
        let limits = out.codex_limits.unwrap();
        assert_eq!(limits.as_of, "1970-01-01T00:00:01.000Z");
        assert_eq!(limits.windows[0].window, "5-hour");
        assert!(limits.windows[0].reset_since);
        assert!(!limits.windows[1].reset_since);
    }

    fn path(p: &str) -> PathBuf {
        PathBuf::from(p)
    }

    #[test]
    fn catalog_lists_every_tool_and_marks_kill_port_destructive() {
        let catalog = tool_catalog();
        let names: Vec<&str> = catalog.iter().map(|t| t.name.as_str()).collect();
        for expected in [
            "list_ports",
            "whois",
            "get_free_port",
            "kill_port",
            "wait_for_port",
            "my_footprint",
            "get_usage",
            "get_config",
            "audit_session",
            "check_secrets",
            "check_rules",
            "check_skills",
            "doctor",
            "get_limits",
            "disk_footprint",
            "spotlight_status",
            "search_history",
        ] {
            assert!(names.contains(&expected), "missing {expected}: {names:?}");
        }
        assert_eq!(
            names.len(),
            17,
            "a tool was added: extend TOOL_ORDER and this list"
        );
        assert_eq!(names[0], "list_ports");
        let kill = catalog
            .iter()
            .find(|t| t.name == "kill_port")
            .expect("kill_port");
        assert!(kill.destructive && !kill.read_only);
        assert!(catalog
            .iter()
            .filter(|t| t.name != "kill_port")
            .all(|t| !t.destructive));
        assert!(catalog
            .iter()
            .filter(|t| t.name != "kill_port")
            .all(|t| t.read_only || t.name == "get_free_port" || t.name == "wait_for_port"));
        assert!(catalog
            .iter()
            .all(|t| !t.summary.is_empty() && t.summary.ends_with('.')));
    }

    #[test]
    fn first_sentence_skips_abbreviations() {
        assert_eq!(first_sentence("One. Two."), "One.");
        assert_eq!(
            first_sentence("Use e.g. this. Then that."),
            "Use e.g. this."
        );
        assert_eq!(first_sentence("No full stop"), "No full stop");
    }

    #[test]
    fn disabled_tools_leave_the_router() {
        let settings = McpSettings {
            disabled_tools: ["kill_port".to_owned(), "nope".to_owned()].into(),
        };
        let server = YardmasterServer::with_settings(&settings);
        let names: Vec<String> = server
            .tool_router
            .list_all()
            .iter()
            .map(|t| t.name.to_string())
            .collect();
        assert!(!names.iter().any(|n| n == "kill_port"));
        assert!(names.iter().any(|n| n == "whois"));
        assert_eq!(names.len(), tool_catalog().len() - 1);
    }

    #[test]
    fn sections_parse_and_reject_unknown() {
        let all = Section::parse(None).unwrap();
        assert_eq!(all, Section::All);
        assert!(all.includes(Section::Mcp) && all.includes(Section::Findings));
        assert_eq!(Section::parse(Some(" ALL ")).unwrap(), Section::All);
        let one = Section::parse(Some("Findings")).unwrap();
        assert!(one.includes(Section::Findings) && !one.includes(Section::Mcp));
        assert!(Section::parse(Some("nope")).is_err());
    }

    #[test]
    fn parse_agent_trims_and_lowercases() {
        assert_eq!(parse_agent(None).unwrap(), None);
        assert_eq!(parse_agent(Some("   ")).unwrap(), None);
        assert_eq!(
            parse_agent(Some(" Claude-Code ")).unwrap(),
            Some(Agent::ClaudeCode)
        );
        assert_eq!(parse_agent(Some("CODEX")).unwrap(), Some(Agent::Codex));
        assert!(parse_agent(Some("unknown")).is_err());
    }

    fn inventory() -> yardmaster_agents::Inventory {
        use yardmaster_agents::config::{
            Finding, FindingCode, McpServer, Scope, Severity, Transport,
        };
        let server = |agent: Agent, scope: Scope, project: Option<PathBuf>| McpServer {
            agent,
            name: "figma".into(),
            scope,
            project,
            source: PathBuf::from("/h/.claude.json"),
            transport: Transport::Http {
                url: "https://user:pw@mcp.example.com/sse?token=abc".into(),
            },
            enabled: true,
            env_keys: vec!["TOKEN".into()],
            has_secrets: true,
            identity: "https://mcp.example.com/sse".into(),
        };
        let finding = |project: Option<PathBuf>| Finding {
            severity: Severity::Warn,
            code: FindingCode::BlanketAllow,
            agent: Some(Agent::ClaudeCode),
            scope: Scope::Project,
            project,
            source: PathBuf::from("/w/web/.claude/settings.json"),
            message: "allows every shell command".into(),
        };
        yardmaster_agents::Inventory {
            mcp: vec![
                server(Agent::ClaudeCode, Scope::User, None),
                server(Agent::Codex, Scope::User, None),
                server(Agent::ClaudeCode, Scope::Local, Some(path("/w/web"))),
                server(Agent::ClaudeCode, Scope::Local, Some(path("/w/api"))),
            ],
            findings: vec![
                finding(Some(path("/w/web/admin"))),
                finding(Some(path("/w/api"))),
                finding(None),
            ],
            ..yardmaster_agents::Inventory::default()
        }
    }

    #[test]
    fn config_filters_by_project_and_section() {
        let mut inv = inventory();
        filter_project(&mut inv, std::path::Path::new("/w/web"));
        assert_eq!(inv.mcp.len(), 3, "user-level plus the web project");
        assert_eq!(
            inv.findings.len(),
            2,
            "web/admin starts with web, api dropped"
        );

        let out = config_output(&inv, Section::parse(Some("findings")).unwrap());
        assert!(
            out.mcp.is_empty() && out.skills.is_empty() && out.rules.is_empty(),
            "expected nothing"
        );
        assert_eq!(out.findings.len(), 2);
        assert_eq!(out.findings[0].severity, "warn");
        assert_eq!(out.findings[0].code, "blanket_allow");

        let out = config_output(&inv, Section::parse(Some("mcp")).unwrap());
        assert!(out.findings.is_empty(), "{:?}", out.findings);
        assert_eq!(out.mcp.len(), 1, "same identity groups across agents");
        assert_eq!(out.mcp[0].agents.len(), 2);
        assert_eq!(out.mcp[0].entries.len(), 3);
        assert!(out.mcp[0].has_secrets);
        let json = serde_json::to_string(&out).unwrap();
        assert!(
            !json.contains("token=abc") && !json.contains("pw@"),
            "{json}"
        );
        assert_eq!(out.mcp[0].transport, "http https://mcp.example.com/sse");
    }

    #[test]
    fn audit_filters_risky_and_caps_actions() {
        use yardmaster_agents::hygiene::{Action, ActionKind, Audit, Counted, Counts, Risk};
        let action = |index: usize, risks: Vec<Risk>| Action {
            index,
            at: Some("2026-10-01T00:00:00Z".into()),
            kind: ActionKind::Command,
            tool: "Bash".into(),
            detail: Some("rm -rf build".into()),
            risks,
        };
        let meta = || SessionMeta {
            agent: "Codex".into(),
            id: "s1".into(),
            cwd: Some("/w".into()),
        };
        let audit = Audit {
            actions: vec![action(0, vec![]), action(1, vec![Risk::Destructive])],
            commands: vec![Counted {
                text: "rm -rf build".into(),
                count: 2,
            }],
            files_written: vec!["/w/a.rs".into()],
            counts: Counts {
                commands: 2,
                risky: 1,
                ..Counts::default()
            },
            ..Audit::default()
        };
        let all = audit_output(meta(), &audit, false);
        assert!(all.found && !all.truncated);
        assert_eq!(all.actions.len(), 2);
        let risky = audit_output(meta(), &audit, true);
        assert_eq!(risky.actions.len(), 1);
        assert_eq!(risky.actions[0].index, 1);
        assert_eq!(risky.actions[0].kind, "command");
        assert_eq!(risky.actions[0].risks, vec!["deletes recursively"]);
        assert_eq!(risky.counts.as_ref().unwrap().risky, 1);

        let many = Audit {
            actions: (0..AUDIT_MAX_ACTIONS + 5)
                .map(|i| action(i, vec![]))
                .collect(),
            ..Audit::default()
        };
        let capped = audit_output(meta(), &many, false);
        assert_eq!(capped.actions.len(), AUDIT_MAX_ACTIONS);
        assert!(capped.truncated);

        let none = not_found(NO_OWN_SESSION);
        assert!(!none.found && none.hint.contains("session_id"));
    }

    #[test]
    fn config_and_audit_mask_secrets_and_preserve_at_in_url_paths() {
        use yardmaster_agents::config::{
            Finding, FindingCode, Permission, Scope, Severity, Skill, Transport,
        };
        use yardmaster_agents::hygiene::Audit;
        let token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";

        assert_eq!(
            transport_label(&Transport::Http {
                url: "https://mcp.example.com/@org/pkg?k=v".into(),
            }),
            "http https://mcp.example.com/@org/pkg"
        );
        assert_eq!(
            transport_label(&Transport::Http {
                url: "https://user:p@ss@mcp.example.com/@org/pkg#frag".into(),
            }),
            "http https://mcp.example.com/@org/pkg"
        );
        // A base64 password with `/` in it must not reach the client, and a token on its
        // own line must still be seen after control characters become spaces.
        assert_eq!(
            transport_label(&Transport::Http {
                url: "https://user:pa/ss@host.example.com/mcp".into(),
            }),
            "http https://host.example.com/mcp"
        );
        assert_eq!(
            clean_secret("line one.\nghp_abcdefghijklmnopqrstuvwxyz0123456789"),
            "line one. ***"
        );
        assert_eq!(
            clean_secret("note\nghp_abcdefghijklmnopqrstuvwxyz0123456789\nend"),
            "note *** end"
        );
        let url_with_token = transport_label(&Transport::Http {
            url: format!("https://mcp.example.com/{token}"),
        });
        assert!(!url_with_token.contains(token), "{url_with_token}");

        let inv = yardmaster_agents::Inventory {
            permissions: vec![Permission {
                agent: Agent::ClaudeCode,
                scope: Scope::User,
                project: None,
                setting: "allow".into(),
                values: vec![format!("Bash(curl -H {token})\u{1b}[31m")],
                source: path("/h/.claude/settings.json"),
            }],
            skills: vec![Skill {
                name: "demo".into(),
                description: Some(format!("uses {token}\u{1b}[0m")),
                canonical: None,
                installs: Vec::new(),
                problems: Vec::new(),
            }],
            findings: vec![Finding {
                severity: Severity::Warn,
                code: FindingCode::BlanketAllow,
                agent: Some(Agent::ClaudeCode),
                scope: Scope::User,
                project: None,
                source: path("/h/.claude/settings.json"),
                message: format!("contains {token}\u{1b}[0m"),
            }],
            ..yardmaster_agents::Inventory::default()
        };
        let out = config_output(&inv, Section::All);
        assert!(!out.permissions[0].values[0].contains(token));
        assert!(!out.permissions[0].values[0].contains('\u{1b}'));
        assert!(!out.skills[0]
            .description
            .as_deref()
            .unwrap()
            .contains(token));
        assert!(!out.skills[0]
            .description
            .as_deref()
            .unwrap()
            .contains('\u{1b}'));
        assert!(!out.findings[0].message.contains(token));
        assert!(!out.findings[0].message.contains('\u{1b}'));

        let mut files = vec![format!("/tmp/{token}\u{1b}[31m")];
        files.extend((0..AUDIT_MAX_FILES_WRITTEN + 5).map(|i| format!("/tmp/f{i}")));
        let audit = Audit {
            files_written: files,
            ..Audit::default()
        };
        let meta = SessionMeta {
            agent: "Codex".into(),
            id: "s1".into(),
            cwd: None,
        };
        let audit_out = audit_output(meta, &audit, false);
        assert!(audit_out.truncated);
        assert_eq!(audit_out.files_written.len(), AUDIT_MAX_FILES_WRITTEN);
        assert!(!audit_out.files_written[0].contains(token));
        assert!(!audit_out.files_written[0].contains('\u{1b}'));
    }

    #[test]
    fn filter_project_filters_sources_remove_lines_budgets_and_skill_problems() {
        use yardmaster_agents::config::{
            FindingCode, ProjectBudget, RemoveLine, Scope, Skill, SkillInstall, SkillLink,
            SkillProblem, SkillProblemCode, Source,
        };
        let src = |project: Option<&str>, file: &str| Source {
            agent: Agent::ClaudeCode,
            scope: if project.is_some() {
                Scope::Project
            } else {
                Scope::User
            },
            project: project.map(path),
            path: path(file),
            bytes: 10,
            modified_ms: None,
            problem: None,
        };
        let rm = |project: &str, line: &str| RemoveLine {
            code: FindingCode::BlanketAllow,
            agent: Some(Agent::ClaudeCode),
            scope: Scope::Project,
            project: Some(path(project)),
            source: path(project).join(".claude/settings.json"),
            line: line.into(),
        };
        let install = |project: &str| SkillInstall {
            agent: Agent::ClaudeCode,
            scope: Scope::Project,
            project: Some(path(project)),
            path: path(project).join(".claude/skills/s"),
            link: SkillLink::Native,
            in_sync: None,
        };
        let problem = |project: &str, detail: &str| SkillProblem {
            path: path(project).join(".claude/skills/s/SKILL.md"),
            code: SkillProblemCode::NoName,
            detail: detail.into(),
        };
        let mut inv = yardmaster_agents::Inventory {
            sources: vec![
                src(None, "/h/.claude/settings.json"),
                src(Some("/w/web"), "/w/web/.mcp.json"),
                src(Some("/w/other"), "/w/other/.mcp.json"),
            ],
            remove_lines: vec![rm("/w/web", "a"), rm("/w/other", "b")],
            budgets: vec![
                ProjectBudget {
                    project: path("/w/web"),
                    agents: Vec::new(),
                },
                ProjectBudget {
                    project: path("/w/other"),
                    agents: Vec::new(),
                },
            ],
            skills: vec![Skill {
                name: "s".into(),
                description: None,
                canonical: None,
                installs: vec![install("/w/web"), install("/w/other")],
                problems: vec![problem("/w/web", "web"), problem("/w/other", "other")],
            }],
            ..yardmaster_agents::Inventory::default()
        };
        filter_project(&mut inv, Path::new("/w/web"));
        assert_eq!(inv.sources.len(), 2);
        assert!(inv
            .sources
            .iter()
            .all(|s| s.path != path("/w/other/.mcp.json")));
        assert_eq!(inv.remove_lines.len(), 1);
        assert_eq!(inv.remove_lines[0].line, "a");
        assert_eq!(inv.budgets.len(), 1);
        assert_eq!(inv.budgets[0].project, path("/w/web"));
        assert_eq!(inv.skills.len(), 1);
        assert_eq!(inv.skills[0].problems.len(), 1);
        assert_eq!(inv.skills[0].problems[0].detail, "web");
    }
}
