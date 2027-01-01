// Mirrors the serde shapes of `yardmaster-core` and `yardmaster-app`. Keep in sync by hand;
// the Rust side is the source of truth and the UI never derives port facts itself.

export type Protocol = "tcp" | "udp";
export type BindScope = "loopback" | "network";
export type Category = "dev" | "database" | "docker" | "editor" | "system" | "other";

export interface Classification {
  category: Category;
  hidden_by_default: boolean;
  helper_port: boolean;
  protected_by_default: boolean;
}

/** Unit variants serialise as kebab-case strings, `Other(String)` as `{ other }`. */
export type Agent = string | { other: string };

/** Known vendor agent ids in canonical display order. */
export type KnownAgentId =
  | "claude-code"
  | "codex"
  | "cursor"
  | "gemini-cli"
  | "opencode"
  | "antigravity"
  | "pi"
  | "qwen-code"
  | "kimi-code";

/** Canonical filter choices for every view that scopes by agent. */
export const KNOWN_AGENTS: readonly { value: KnownAgentId; label: string }[] = [
  { value: "claude-code", label: "Claude Code" },
  { value: "codex", label: "Codex" },
  { value: "cursor", label: "Cursor" },
  { value: "gemini-cli", label: "Gemini CLI" },
  { value: "opencode", label: "OpenCode" },
  { value: "antigravity", label: "Antigravity" },
  { value: "pi", label: "Pi" },
  { value: "qwen-code", label: "Qwen Code" },
  { value: "kimi-code", label: "Kimi Code" },
];

/** Serde id of an agent (`claude-code`, or the free text of `Other`; `"other"` when absent). */
export function agentId(agent: Agent | null | undefined): string {
  if (agent == null) return "other";
  return typeof agent === "string" ? agent : agent.other;
}

export interface AgentOwner {
  agent: Agent;
  confidence: "agent" | "editor_terminal";
  evidence: "declared" | "environment" | "ancestry";
  session_id: string | null;
  session_pid: number | null;
  session_alive: boolean | null;
  entrypoint: string | null;
}

export type OrphanReason = "cwd_deleted" | "agent_session_ended" | "launcher_gone";

export type GitHead =
  | { kind: "branch"; value: string }
  | { kind: "detached"; value: string }
  | { kind: "unknown" };

export interface WorktreeInfo {
  name: string;
  main_root: string | null;
  agent_managed: boolean;
  gitdir_missing: boolean;
}

export interface GitInfo {
  repo_root: string;
  git_dir: string;
  common_dir: string;
  head: GitHead;
  worktree: WorktreeInfo | null;
}

export interface FrameworkTag {
  framework: string;
  version_major: number | null;
  source: "cmdline" | "dependency";
}

export interface Manifest {
  path: string;
  kind: string;
  name: string | null;
  deps: Record<string, string>;
  workspace_root: boolean;
}

export interface Workspace {
  root: string;
  root_name: string;
  package_label: string;
}

export interface ProjectInfo {
  name: string;
  name_source: string;
  root: string;
  manifest: Manifest | null;
  kind: string;
  framework: FrameworkTag | null;
  git: GitInfo | null;
  workspace: Workspace | null;
}

export interface PortEntry {
  port: number;
  protocol: Protocol;
  bind_addrs: string[];
  scope: BindScope;
  pid: number;
  parent_pid: number | null;
  process_name: string;
  exe: string | null;
  cmdline: string[];
  cwd: string | null;
  cwd_exists: boolean;
  started_at: number | null;
  cpu_percent: number;
  memory_bytes: number;
  user: string | null;
  same_user: boolean;
  project: ProjectInfo | null;
  agent: AgentOwner | null;
  orphan: OrphanReason | null;
  classification: Classification;
}

export interface RowKey {
  pid: number;
  port: number;
  protocol: Protocol;
}

export interface RowDisplay {
  title: string;
  label: string | null;
  pinned: boolean;
  user_hidden: boolean;
  project: string | null;
  framework: string | null;
  branch: string | null;
  worktree: string | null;
  agent: string | null;
  agent_alive: boolean | null;
  orphan: string | null;
  url: string | null;
  lan_url: string | null;
  safety: string;
  memory: string;
}

export interface Opener {
  id: string;
  name: string;
  kind: "editor" | "terminal";
  /** The app's own icon as a data: URL, when the OS exposes one. */
  icon: string | null;
}

export interface NavigatePayload {
  view: "list" | "settings";
}

export interface PortRow {
  key: RowKey;
  display: RowDisplay;
  entry: PortEntry;
}

export interface SnapshotPayload {
  taken_at_ms: number;
  rows: PortRow[];
}

export interface Diff {
  added: PortRow[];
  removed: RowKey[];
  updated: PortRow[];
}

export interface ErrorPayload {
  message: string;
}

export type RefuseReason =
  | { kind: "protected"; matched: string }
  | { kind: "own_process" }
  | { kind: "system_pid" }
  | { kind: "other_user" }
  | { kind: "identity_mismatch"; expected: string; actual: string };

export type KillOutcome =
  | { state: "already_gone" }
  | { state: "refused"; reason: RefuseReason }
  | { state: "terminated" }
  | { state: "forced" }
  | { state: "still_running" }
  | { state: "permission_denied" };

export interface ChildOutcome {
  pid: number;
  name: string;
  outcome: KillOutcome;
}

export interface KillReport {
  port: number;
  protocol: Protocol;
  pid: number;
  process_name: string;
  outcome: KillOutcome;
  children: ChildOutcome[];
  port_free: boolean;
  supervisor_hint: string | null;
  elapsed_ms: number;
}

export type Theme = "system" | "light" | "dark";
export type Accent = "amber" | "blue" | "green" | "violet" | "rose" | "teal" | "graphite";
export type TextSize = "small" | "medium" | "large";
export type TextWeight = "light" | "regular" | "bold";
export type TrayIcon = "mark" | "dot";
export type TrayCount = "off" | "all" | "dev";

/** What a menu-bar slot shows (`yardmaster_core::MenuModule`). */
export type MenuModule = "mark" | "agents" | "ports" | "dev_ports" | "tokens" | "claude_limit" | "codex_limit" | "disk";
/** How a slot draws its value; bars and ring apply to limits only (`SlotStyle`). */
export type SlotStyle = "text" | "stacked" | "bars" | "ring";
export interface MenuSlot {
  module: MenuModule;
  style: SlotStyle;
}

/** The menu-bar item drawn by Rust (`menubar::Preview`): alpha only, the WebView tints it. */
export interface MenuBarPreview {
  /** Pixels at 2×; the item is half as many points. */
  width: number;
  height: number;
  /** One alpha byte per pixel, row-major, base64. */
  alpha: string;
  /** How many of the requested slots fit in 150 pt. */
  shown: number;
  /** The slots as one line of text (`CC 13% · AG 3·1`). */
  text: string;
}
/** Mirrors `commands::AppVersion`: the build shown at the bottom of Settings. */
export interface AppVersion {
  version: string;
  build: string;
}

export type Assistant = "claude" | "chatgpt" | "perplexity";
export type SearchEngine = "duckduckgo" | "google" | "kagi";

/** Mirrors `yardmaster_core::HygieneScan`. */
export type HygieneScan = "off" | "six_hours" | "daily" | "weekly";

/** When Reclaim measures dev data in the background (`yardmaster_core::config::ReclaimScan`). */
export type ReclaimScan = "off" | "launch" | "daily" | "every_6_hours";

/** Mirrors `yardmaster_core::AppSettings`; ranges are clamped on the Rust side too. */
export interface AppSettings {
  shortcut: string | null;
  notify_new_ports: boolean;
  notify_orphans: boolean;
  notify_agents: boolean;
  notify_quota: boolean;
  /** Scheduled secret scan for the Hygiene tab; `off` by default. */
  hygiene_scan: HygieneScan;
  /** Notice when a scheduled scan finds new high-confidence credentials. */
  notify_hygiene: boolean;
  /** When Reclaim moves safe dev data to the Trash by itself. */
  auto_clean: "off" | "daily" | "weekly" | "monthly" | "low_space";
  /** Catalog target ids auto clean may move. */
  auto_clean_targets: string[];
  /** Free space in GB under which the disk counts as low (1–1000). */
  low_space_gb: number;
  /** Notify once when free space falls under `low_space_gb`. Default false. */
  notify_low_space: boolean;
  /** Notify once when what is safe to clean (in all, or one target alone) passes `reclaim_worth_gb`. Default false. */
  notify_reclaim_worth: boolean;
  /** The "worth cleaning" size in GB (1–1000). Default 10. */
  reclaim_worth_gb: number;
  /** Notify once a day when dev data grew by more than `reclaim_growth_gb` since the day before. Default false. */
  notify_reclaim_growth: boolean;
  /** The "fast growth" size in GB per day (1–1000). Default 5. */
  reclaim_growth_gb: number;
  /** Look for project build output in the folders agents were started in. Default true. */
  reclaim_agent_folders: boolean;
  /** Extra folders to look for project build output in (absolute paths). Default []. */
  reclaim_roots: string[];
  /** Folders Reclaim never offers (`~/code/keep`). */
  reclaim_exclude: string[];
  /** Offer old installers and archives in Downloads. Default false (macOS asks for access to Downloads). */
  reclaim_downloads: boolean;
  /** When Reclaim measures in the background. Default `daily`. */
  reclaim_scan: ReclaimScan;
  /** Agent icons in vendor colours; `false` draws them in ink. */
  colored_agent_icons: boolean;
  show_hidden: boolean;
  theme: Theme;
  accent: Accent;
  /** Percent, 70–100. */
  panel_opacity: number;
  text_size: TextSize;
  text_weight: TextWeight;
  /** Logical pixels, 340–560. */
  window_width: number;
  /** Logical pixels, 360–900. */
  window_height: number;
  tray_icon: TrayIcon;
  /** Read only while `menu_bar` is null (the slots replaced it). */
  tray_count: TrayCount;
  /** Menu-bar slots in order; null until the user arranges them (then `tray_count` decides). */
  menu_bar: MenuSlot[] | null;
  tray_pulse: boolean;
  tray_attention: boolean;
  assistant: Assistant;
  search_engine: SearchEngine;
  claude_limits_source: LimitsSource;
  keychain_access: KeychainAccess;
  limits_refresh: LimitsRefresh;
  limits_show: LimitsShow;
  reset_style: ResetStyle;
  show_pace: boolean;
  /** Where Cursor's usage comes from; "off" asks cursor.com nothing. */
  cursor_limits_source: CursorLimitsSource;
  /** Ask chatgpt.com for Codex's free limit resets. */
  codex_resets: boolean;
  /** Ask the Gemini app (its built-in Antigravity agent) for its quota over loopback while it runs. Saved together with `gemini_cli_limits`: one switch. */
  gemini_local_limits: boolean;
  /** Ask gemini.google.com for the Gemini app's quota with a cookie the user pasted. */
  gemini_web_limits: boolean;
  /** Ask the `agy` CLI that ships with the Gemini app for its quota while the app is closed. */
  gemini_cli_limits: boolean;
  /** Show estimated API list prices in Usage from LiteLLM's public table; off by default. */
  prices_enabled: boolean;
  /** Look for a new Yardmaster release once a day on GitHub; nothing installs until the user clicks. */
  update_check: boolean;
  /** Agent ids in the order the user arranged the limits cards; the rest follow. */
  limits_order: string[];
  /** Agent ids whose limits card the user hid. */
  limits_hidden: string[];
  /** Window ids (`<agent id>/<window key>`, e.g. `claude-code/10080:Fable`) in the order the user arranged the bars; the rest follow. */
  limits_windows_order: string[];
  /** Window ids whose bar the user hid. */
  limits_windows_hidden: string[];
  /** How the Usage view draws each limit window. */
  usage_limit_style: LimitStyle;
  /** How the Now tab's Limits tile draws each limit window. */
  now_limit_style: LimitStyle;
  /** Now tile ids (`NowTileId`) in the order the user arranged them; unknown ids are ignored, the rest follow. */
  now_tiles: string[];
  /** Now tile ids the user hid. */
  now_tiles_hidden: string[];
  /** Agent ids hidden from the Now Limits tile only (the popover and Usage follow `limits_hidden`). */
  now_limits_hidden: string[];
  /** Window ids (`<agent id>/<window key>`) hidden from the Now Limits tile only. */
  now_windows_hidden: string[];
  /** Show the Now summary as the first tab of the tray popover (on by default). */
  popover_now: boolean;
  /** Popover Now section ids (`PopoverSectionId`) in the user's order; unknown ids are ignored, the rest follow. */
  popover_sections: string[];
  /** Popover Now section ids the user hid. */
  popover_sections_hidden: string[];
  /** Popover Now section ids folded to their title line. */
  popover_sections_collapsed: string[];
  /** Which windows the popover's Now Limits section shows per tool. */
  popover_limit_windows: LimitWindows;
  /** How the popover's Now Limits section draws each window. */
  popover_limit_style: LimitStyle;
  /** Agent ids hidden from the popover's Now Limits section only. */
  popover_limits_hidden: string[];
  /** Window ids (`<agent id>/<window key>`) hidden from the popover's Now Limits section only. */
  popover_windows_hidden: string[];
  /** Pace line (`8% in reserve`) under each window in the popover's Now Limits section. */
  popover_pace: boolean;
  /** Main window sidebar stays open with labels; off: an icon rail that opens on hover. */
  sidebar_pinned: boolean;
  /** Agents whose column the Config → Skills matrix hides. */
  skills_hidden_agents: Agent[];
  /** Claude Code's folder when the app cannot see the shell's `CLAUDE_CONFIG_DIR`; null follows it, else `~/.claude`. */
  claude_config_dir: string | null;
  /** Interface language: a code from `src/i18n/locales.json`, or "system" for the OS language. */
  language: string;  /** The Spotlight page (macOS only). */
  spotlight: SpotlightSettings;
}

/** Mirrors `yardmaster_core::McpSettings`: what Yardmaster's own MCP server offers. */
export interface McpSettings {
  /** Tool names the server does not offer. */
  disabled_tools: string[];
}

export type LimitsSource = "auto" | "oauth" | "web" | "cli" | "off";
/** Mirrors `yardmaster_core::CursorLimitsSource`. */
export type CursorLimitsSource = "off" | "app" | "cookie";
export type KeychainAccess = "never" | "on_click" | "always";
export type LimitsRefresh =
  | "manual"
  | "one_minute"
  | "two_minutes"
  | "five_minutes"
  | "fifteen_minutes"
  | "thirty_minutes";
export type LimitsShow = "used" | "left";
export type ResetStyle = "countdown" | "clock";
/** Mirrors `yardmaster_core::LimitStyle`: how a limit window is drawn in the main window. */
export type LimitStyle = "ring" | "bar" | "number";
/** Mirrors `yardmaster_core::LimitWindows`: the window nearest its limit per tool, or every window. */
export type LimitWindows = "closest" | "all";

export const WINDOW_WIDTH = { min: 340, max: 560, default: 400 } as const;
export const WINDOW_HEIGHT = { min: 360, max: 900, default: 520 } as const;
export const PANEL_OPACITY = { min: 70, max: 100, default: 95 } as const;

export const ASSISTANT_NAMES: Record<Assistant, string> = {
  claude: "Claude",
  chatgpt: "ChatGPT",
  perplexity: "Perplexity",
};

export const SEARCH_ENGINE_NAMES: Record<SearchEngine, string> = {
  duckduckgo: "DuckDuckGo",
  google: "Google",
  kagi: "Kagi",
};

export interface Config {
  protected: string[];
  labels: Record<string, string>;
  pins: string[];
  hidden: string[];
  app: AppSettings;
  mcp: McpSettings;
}

export interface AnchorPayload {
  /** Arrow x in logical px from the window's left edge; null when not under an icon. */
  arrow_x: number | null;
}

export interface ConfigPayload {
  config: Config;
  path: string | null;
  /** Why the last change could not be saved. */
  error: string | null;
  /** Set when the file could not be read at start, so the defaults are in use. */
  unread: UnreadConfig | null;
}

export interface UnreadConfig {
  error: string;
  /** Where the file was moved before the first save; null until then. */
  kept_at: string | null;
}

export function rowId(key: RowKey): string {
  return `${key.pid}:${key.port}:${key.protocol}`;
}

/* --- agent sessions (yardmaster-agents, app `sessions.rs`) ------------------------------ */

/** Mirrors `yardmaster_agents::TokenTotals`. `input` never includes cached input. */
export interface TokenTotals {
  input: number;
  cache_read: number;
  cache_write: number;
  output: number;
  reasoning: number;
}

/** Mirrors `yardmaster_agents::Session`. */
export interface Session {
  agent: Agent;
  id: string;
  title: string | null;
  /** The first thing the user asked, on one line. */
  first_prompt: string | null;
  cwd: string | null;
  git_branch: string | null;
  agent_version: string | null;
  models: string[];
  started_at: string | null;
  last_activity_at: string | null;
  modified_ms: number | null;
  turns: number;
  tokens: TokenTotals;
  subagents: number;
  subagent: boolean;
  archived: boolean;
  paths: string[];
  bytes: number;
  /** The database holding the session when it has no files of its own (OpenCode). */
  store?: string;
  skipped_lines: number;
}

export interface SessionDisplay {
  agent: string;
  /** The vendor's title, else the first prompt, else `Untitled`. */
  title: string;
  /** `title` is the first prompt rather than a recorded title. */
  from_prompt: boolean;
  untitled: boolean;
  /** The first prompt, for the detail row. */
  prompt: string | null;
  project: string;
  folder: string | null;
  active: string | null;
  size: string;
  tokens: string;
  models: string;
  tags: string[];
  /** `cd <folder> && claude --resume <id>`. */
  resume: string | null;
}

export interface SessionRow {
  key: string;
  display: SessionDisplay;
  session: Session;
}

export interface StorageGroup {
  label: string;
  detail: string | null;
  bytes: number;
  size: string;
  sessions: number;
  /** 0–100, rounded. */
  percent: number;
}

export interface Storage {
  total_bytes: number;
  total: string;
  sessions: number;
  by_agent: StorageGroup[];
  by_project: StorageGroup[];
}

/** Mirrors `history::SnippetLine`: one match with context, already redacted. */
export interface SnippetLine {
  /** `You`, `Claude Code`. */
  who: string;
  before: string;
  matched: string;
  after: string;
}

/** Mirrors `history::SearchRow`. */
export interface SearchRow {
  /** Same key as the History row. */
  key: string;
  /** `3 matches`. */
  matches: string;
  snippets: SnippetLine[];
}

/** Mirrors `history::SearchPayload`. */
export interface SearchPayload {
  query: string;
  /** Newest first. */
  hits: SearchRow[];
  /** `Searched 484.6 MB in 0.12 s`. */
  summary: string;
}

/** Mirrors `history::ExportResult`. */
export interface ExportResult {
  path: string;
  /** `Saved codex-api-aaaaaaaa.md to Downloads`. */
  message: string;
}

/* --- History: prompts, commands, files (yardmaster-agents::prompts / ::activity, app `history.rs`) */

/** Mirrors `history::ActivityRequest` (commands `list_prompts`, `list_commands`, `list_files`). */
export interface ActivityRequest {
  /** Days up to now; 0 is everything on disk. */
  days: number;
  /** Agent serde id (`claude-code`), from a `Facet.value`. */
  agent?: string;
  /** Full folder path, from a `Facet.value`. */
  project?: string;
  query?: string;
  /** Commands only. */
  risky_only?: boolean;
}

/** Mirrors `history::Facet`: one choice of an agent or project filter. */
export interface Facet {
  value: string;
  /** `Claude Code`, `shop`. */
  label: string;
  /** `~/code/shop` for a project. */
  detail: string | null;
}

/** Mirrors `history::PromptRow`. Text arrives with secrets masked. */
export interface PromptRow {
  id: string;
  agent: Agent;
  agent_label: string;
  text: string;
  /** `Mon 9 Nov 14:02`; empty when not recorded. */
  when: string;
  /** `2 hours ago`; empty when not recorded. */
  age: string;
  project: string;
  folder: string | null;
  /** The session it was typed in (`agent:id`), when still listed. */
  session_key: string | null;
  /** Only the session's first prompt is known for this agent. */
  first_only: boolean;
}

/** Mirrors `history::PromptsPayload`. */
export interface PromptsPayload {
  rows: PromptRow[];
  /** `798 prompts in the last 30 days · newest 500 shown`. */
  summary: string;
  agents: Facet[];
  projects: Facet[];
  notes: string[];
}

/** Mirrors `history::CommandRowView`. Text arrives with secrets masked. */
export interface CommandRunRow {
  id: string;
  agent: Agent;
  agent_label: string;
  text: string;
  /** `Bash`, `shell`. */
  tool: string;
  /** `Mon 9 Nov 14:02`; only the day when `timed` is false. */
  when: string;
  age: string;
  /** The time is the call's own, not the session's. */
  timed: boolean;
  project: string;
  folder: string | null;
  session_key: string;
  /** `deletes recursively`, `runs as root`. */
  risks: string[];
}

/** Mirrors `history::CommandsPayload`. */
export interface CommandsPayload {
  rows: CommandRunRow[];
  /** `838 commands from 24 sessions in the last 30 days · 150 flagged`. */
  summary: string;
  /** `Read 25 sessions in 0.4 s`. */
  detail: string;
  agents: Facet[];
  projects: Facet[];
  notes: string[];
}

/** Mirrors `history::FileRowView`. */
export interface FileRow {
  id: string;
  /** Relative to the project, else with `~`. */
  path: string;
  full: string;
  /** `edited`, `written`, `written, edited`. */
  kinds: string;
  /** `3 changes`. */
  changes: string;
  agents: Agent[];
  agent_labels: string;
  when: string;
  age: string;
  /** The session of the latest change (`agent:id`). */
  session_key: string;
}

/** Mirrors `history::ProjectFilesView`. */
export interface ProjectFiles {
  id: string;
  project: string;
  folder: string | null;
  /** `12 files · 2 hours ago`. */
  summary: string;
  files: FileRow[];
}

/** Mirrors `history::FilesPayload`. */
export interface FilesPayload {
  projects: ProjectFiles[];
  /** `136 files in 12 projects in the last 30 days · 395 changes`. */
  summary: string;
  detail: string;
  agents: Facet[];
  projects_filter: Facet[];
  notes: string[];
}

export interface SessionsPayload {
  scanned_at_ms: number;
  duration_ms: number;
  rows: SessionRow[];
  storage: Storage;
  notes: string[];
}

/** Main window tabs; mirrors `dashboard::TABS`. */
export type DashboardTab = "now" | "reclaim" | "history" | "usage" | "config" | "hygiene" | "settings";

/** The Reclaim page a request opens: a catalog target's page, or the overview (`target: null`). */
export interface ReclaimFocus {
  target: string | null;
}

/** Mirrors `dashboard::TabRequest`; `focus` only comes with `reclaim` (a notification's click). */
export interface DashboardTabPayload {
  tab: DashboardTab;
  focus?: ReclaimFocus;
  /** The app's first launch: say where Yardmaster lives once the window closes. */
  welcome?: boolean;
}

/* --- live agent sessions (yardmaster-agents::live, app `agents_view.rs`) --------------- */

export type LiveStatus = "working" | "waiting" | "idle" | "unknown";

export interface Footprint {
  pids: number[];
  memory_bytes: number;
  cpu_percent: number;
  ports: number[];
  children: string[];
}

/** A process recorded with enough identity that a recycled PID is refused. */
export interface ProcessTarget {
  pid: number;
  name: string;
  exe: string | null;
  started_at: number | null;
  same_user: boolean;
}

export type TerminalKind =
  | "apple_terminal"
  | "i_term"
  | "kitty"
  | "wez_term"
  | "alacritty"
  | "ghostty"
  | "hyper"
  | "warp"
  | "windows_terminal"
  | "con_host"
  | "gnome_terminal"
  | "konsole"
  | "vs_code"
  | "cursor"
  | "windsurf"
  | "zed"
  | "other";

/** The terminal or editor hosting a live session. */
export interface Terminal {
  kind: TerminalKind;
  label: string;
  pid: number | null;
  session: string | null;
  tmux_pane: string | null;
}

/** A linked git worktree a session works in. */
export interface Worktree {
  path: string;
  repo: string;
  branch: string | null;
}

/** What `focus_session` brought to the front. */
export interface Focused {
  what: string;
  exact: boolean;
}

export interface LiveSession {
  agent: Agent;
  pid: number;
  session_id: string | null;
  title: string | null;
  cwd: string | null;
  status: LiveStatus;
  status_since_ms: number | null;
  started_at_ms: number | null;
  entrypoint: string | null;
  transcript: string | null;
  process: ProcessTarget;
  /** Trees the session started that were reparented away from it. */
  detached: ProcessTarget[];
  terminal: Terminal | null;
  worktree: Worktree | null;
  footprint: Footprint;
}

export interface AgentDisplay {
  agent: string;
  title: string;
  /** False for sessions hosted by the Claude desktop app. */
  can_end: boolean;
  project: string | null;
  folder: string | null;
  status: LiveStatus;
  status_label: string;
  since: string | null;
  host: string | null;
  /** `iTerm2`, `VS Code`: where the session runs, when known. */
  terminal: string | null;
  /** The terminal is known, so "Go to terminal" works. */
  can_focus: boolean;
  /** `worktree feature/x`, `worktree (detached HEAD)`. */
  worktree: string | null;
  /** `of web-app`. */
  worktree_detail: string | null;
  meta: string;
  ports: number[];
}

export interface AgentRow {
  key: string;
  display: AgentDisplay;
  live: LiveSession;
}

export interface AgentsPayload {
  taken_at_ms: number;
  rows: AgentRow[];
  waiting: number;
  /** `2 agents · 1 waiting`; empty when nothing runs. */
  summary: string;
  leftovers: LeftoverRow[];
  /** How many leftovers "Stop all" would stop. */
  sweepable: number;
  /** `2 left behind · 380 MB`; empty when there are none. */
  leftover_summary: string;
  /** Sessions that ended today while Yardmaster watched, newest first. */
  ended: EndedRow[];
  /** Live sessions per usage agent (the Gemini app under Gemini CLI), keyed like limits rows; agents with none left out. */
  per_agent: AgentRunning[];
}

/** Mirrors `agents_view::AgentRunning`. */
export interface AgentRunning {
  /** The id limits rows carry (`limitKey`). */
  key: string;
  running: number;
  /** Of those, blocked on the user. */
  waiting: number;
}

/** Mirrors `agents_view::EndedRow`. */
export interface EndedRow {
  key: string;
  agent: Agent;
  /** `Claude Code`. */
  agent_label: string;
  title: string;
  project: string | null;
  ended_at_ms: number;
  /** `Ended 14:32`. */
  ended: string;
}

export type LeftoverReason = "session_ended" | "session_unknown";

export interface Leftover {
  agent: Agent;
  session_id: string | null;
  reason: LeftoverReason;
  process: ProcessTarget;
  command: string;
  cwd: string | null;
  footprint: Footprint;
  protected: string | null;
}

export interface LeftoverDisplay {
  agent: string;
  command: string;
  project: string | null;
  folder: string | null;
  meta: string;
  ports: number[];
  /** `Session ended`, `Session unclear`, `Protected (postgres)`. */
  state: string;
  explain: string;
  stoppable: boolean;
  sweepable: boolean;
}

export interface LeftoverRow {
  key: string;
  display: LeftoverDisplay;
  leftover: Leftover;
}

/** Result of ending a session or stopping leftovers, labelled in Rust. */
export interface StopSummary {
  result: "done" | "still_running" | "refused" | "denied";
  message: string;
  can_force: boolean;
}

/** Mirrors `reclaim::PruneRequest`: what the Reclaim view asks to move. */
export interface PruneRequest {
  older_than_days?: number;
  /** Which group to look at; sessions when absent. */
  what?: "sessions" | "caches" | "worktrees" | "all";
  /** OpenCode, Antigravity, and Kimi Code cannot be cleaned up. */
  agent?: "claude-code" | "codex" | "gemini-cli" | "cursor" | "pi" | "qwen-code";
  ids?: string[];
}

export interface PreviewItem {
  key: string;
  /** `session`, `debug log`, `worktree`, … */
  kind: string;
  agent: string;
  title: string;
  project: string;
  /** `Claude Code · app`, or `Codex · temporary clone`. */
  detail: string;
  active: string | null;
  size: string;
}

/** The dry run; `plan_id` runs exactly this plan. */
export interface PrunePreview {
  plan_id: number;
  count: number;
  size: string;
  summary: string;
  refused: string | null;
  items: PreviewItem[];
  more: number;
  /** The Trash folder they go to (`~/.Trash`); empty on Windows. */
  trash_dir: string;
}

export interface ReclaimResult {
  result: "done" | "partial" | "nothing";
  message: string;
  /** A clean only: `Moved 4.2 GB · free space +0.0 GB until you empty the Trash`. */
  accounting?: string | null;
}

export interface BatchRow {
  id: string;
  title: string;
  detail: string;
  size: string;
  bytes: number;
}

/**
 * Mirrors `vendor_archive_view::VendorArchivesPayload` (command `vendor_archives`):
 * chats an agent archived itself (Codex `archived_sessions/`, OpenCode's archived
 * sessions). Read-only; Yardmaster never moves or deletes them.
 */
export interface VendorArchivesPayload {
  /** One group per agent with archived chats, largest first; empty when none. */
  groups: VendorArchiveGroup[];
}

export interface VendorArchiveGroup {
  /** Serde id of the agent (`codex`, `opencode`). */
  agent: string;
  /** `Codex`. */
  label: string;
  sessions: number;
  bytes: number;
  /** `12.3 MB`. */
  size: string;
  /** Where they live, home shortened: `~/.codex/archived_sessions`. */
  dir: string;
  /** `Archived in Codex · newest 3 days ago`. */
  detail: string;
}

/**
 * Mirrors `agent_data_map::AgentDataMapPayload` (command `agent_data_map`): what each
 * agent keeps on disk, by category. Read-only; category totals only.
 */
export interface AgentDataMapPayload {
  /** One per agent with a folder on this machine, largest first. */
  vendors: AgentDataBar[];
}

export interface AgentDataBar {
  /** Serde id of the agent (`claude-code`, `codex`, `gemini-cli`, `opencode`). */
  agent: string;
  /** `Claude Code`. */
  label: string;
  /** Home shortened: `~/.claude`. */
  dir: string;
  bytes: number;
  /** `4.1 GB`. */
  size: string;
  /** Categories with something in them, Kept last. */
  categories: AgentDataCategory[];
}

export interface AgentDataCategory {
  key: "sessions" | "checkpoints" | "logs" | "caches" | "other" | "kept";
  /** `Sessions`, `Logs and debug`, `Kept`, … */
  label: string;
  bytes: number;
  /** `4.1 GB`. */
  size: string;
  /** The locked category: Yardmaster never moves it. */
  kept: boolean;
  /** `3.2 GB older than 30 days can go`, `Kept: Yardmaster never moves these`, or absent. */
  detail: string | null;
}

export interface ArchivePayload {
  bytes: number;
  total: string;
  dir: string;
  batches: BatchRow[];
  notes: string[];
}

/* --- usage (yardmaster-agents::usage, app `usage_view.rs`) ----------------------------- */

/** Mirrors `usage_view::UsageRequest`. */
export interface UsageRequest {
  /** Local days, today included; 0 is everything on disk. */
  days: number;
  agent?: KnownAgentId;
}

/* --- Usage page (yardmaster-agents::usage_detail, app `usage_page.rs`) ---------------- */

/** Mirrors `usage_page::Range`. */
export type UsageRange = "24h" | "7d" | "30d" | "90d" | "all";

/** Mirrors `usage_detail::Count`: which token kinds every number on the page counts. */
export type UsageCount = "all" | "no-cache-reads" | "fresh" | "output";

/** Mirrors `usage_detail::Kind`. */
export type TokenKind = "input" | "cache_read" | "cache_write" | "output";

/** Mirrors `usage_page::UsagePageRequest` (command `get_usage_page`). */
export interface UsagePageRequest {
  range: UsageRange;
  count: UsageCount;
  /** Agents switched off with their chips; their cards stay. */
  hidden: KnownAgentId[];
}

/** Mirrors `usage_detail::AgentCount`. */
export interface AgentCount {
  agent: Agent;
  counted: number;
}

/** Mirrors `usage_page::Kpis`: raw numbers, formatted by the page. */
export interface UsageKpis {
  counted: number;
  /** The period of the same length before; null when nothing on disk is that old, or for "All". */
  previous: number | null;
  /** `counted / previous - 1`; null without a previous period or when it was 0. */
  change: number | null;
  sessions: number;
  per_session: number | null;
  /** 0–1: cache reads ÷ (input + cache reads + cache writes), all kinds. */
  cache_hit: number | null;
  output: number;
  /** 0–1 of every kind. */
  output_share: number | null;
  reasoning: number;
  busiest: { weekday: number; hour: number; counted: number } | null;
}

/** Mirrors `usage_page::PageBucket`. */
export interface UsagePageBucket {
  /** Local start (ms since the epoch). */
  start_ms: number;
  current: boolean;
  counted: number;
  sessions: number;
  tokens: TokenTotals;
  /** Shown agents only, in vendor order. */
  agents: AgentCount[];
  cache_hit: number | null;
}

/** Mirrors `usage_page::AgentCard`. */
export interface UsageAgentCard {
  agent: Agent;
  label: string;
  counted: number;
  sessions: number;
  /** 0–1 of every agent's counted tokens. */
  share: number | null;
  model: string | null;
  /** Counted per bucket, whether hidden or not. */
  series: number[];
  hidden: boolean;
}

/** Mirrors `usage_page::Running`. */
export interface UsageRunning {
  agent: Agent;
  label: string;
  /** Cumulative counted tokens, one per bucket. */
  values: number[];
}

/** Mirrors `usage_page::HeatRow`. */
export interface UsageHeatRow {
  /** 0 is Monday. */
  weekday: number;
  cells: { hour: number; counted: number; step: number; agents: AgentCount[] }[];
}

/** Mirrors `usage_page::PageGroup`. */
export interface UsagePageGroup {
  key: string;
  label: string;
  detail: string | null;
  counted: number;
  sessions: number;
  tokens: TokenTotals;
  cache_hit: number | null;
  lead: Agent | null;
  agents: AgentCount[];
  series: number[];
}

/** Mirrors `usage_page::UsagePage`. */
export interface UsagePage {
  step: "hour" | "day" | "month";
  kinds: TokenKind[];
  kpis: UsageKpis;
  buckets: UsagePageBucket[];
  agents: UsageAgentCard[];
  running: UsageRunning[];
  heat: UsageHeatRow[];
  projects: UsagePageGroup[];
  models: UsagePageGroup[];
  limits: UsageLimits[];
  untracked: string[];
}

/* --- prices (yardmaster-agents::pricing, app `pricing_view.rs`) ---------------------- */

/** Mirrors `pricing_view::PriceStatus`. */
export interface PriceStatus {
  enabled: boolean;
  /** A download runs now. */
  refreshing: boolean;
  /** Why the last download failed; the last table is kept. */
  error: string | null;
  /** When the last download attempt ended (ms). */
  checked_ms: number | null;
  /** When the stored table was downloaded (ms); null when there is none. */
  fetched_ms: number | null;
  /** Models in the stored table. */
  entries: number;
  /** Where the rates come from. */
  source: string;
}

/** Mirrors `pricing_view::PriceSplit`: the estimate per token kind, US dollars. */
export interface PriceSplit {
  input_usd: number;
  output_usd: number;
  cache_read_usd: number;
  cache_write_usd: number;
}

/** Mirrors `pricing_view::PriceRange`: the Prices page's period. */
export type PriceRange = "7d" | "30d" | "90d";

/** Mirrors `pricing_view::PricePageRequest` (command `get_price_view`). */
export interface PricePageRequest {
  range: PriceRange;
  /** By hour instead of by day; only for 7 days. */
  hourly: boolean;
  /** Agents left out of every number except their own row. */
  hidden: KnownAgentId[];
}

/** Mirrors `pricing::Unpriced`: why a model has no list price. */
export type UnpricedReason = "no-model" | "not-a-model" | "alias" | "not-listed";

/** Mirrors `pricing_view::PricePrevious`: the period of the same length before. */
export interface PricePrevious {
  from_ms: number;
  /** This period's start, exclusive. */
  to_ms: number;
  total_usd: number;
  cache_savings_usd: number;
  /** This period against it as a ratio (0.12 = +12 %); null when it priced nothing. */
  change: number | null;
  /** Per bucket of the same step, oldest first. */
  buckets: { cost_usd: number; cumulative_usd: number }[];
}

/** Mirrors `pricing_view::AgentUsd`. */
export interface AgentUsd {
  agent: Agent;
  cost_usd: number;
  cache_savings_usd: number;
}

/** Mirrors `pricing_view::PriceBucket`: one hour or day. */
export interface PriceBucket {
  start_ms: number;
  current: boolean;
  cost_usd: number;
  split: PriceSplit;
  cache_savings_usd: number;
  /** At the uncached list price (estimate + savings). */
  list_usd: number;
  /** Running total up to and with this bucket. */
  cumulative_usd: number;
  /** The bucket at the same place in the period before; null without one. */
  previous_usd: number | null;
  unpriced_tokens: number;
  /** Agents with an estimate, in vendor order. */
  agents: AgentUsd[];
  /** One amount per `PriceView.chart_models`, in that order. */
  models: number[];
  other_models_usd: number;
}

/** Mirrors `pricing_view::ChartModel`: a model the bars name. */
export interface PriceChartModel {
  key: string;
  label: string;
  /** The agent with the most tokens on it: the colour's hue. */
  lead: Agent | null;
  /** 0–3: how far the colour is mixed into the surface. */
  shade: number;
}

/** Mirrors `pricing_view::PriceAgent`. */
export interface PriceAgent {
  agent: Agent;
  label: string;
  hidden: boolean;
  tokens: number;
  unpriced_tokens: number;
  /** Null when nothing it used has a list price (never $0 for that). */
  cost_usd: number | null;
  cache_savings_usd: number;
  previous_usd: number | null;
  change: number | null;
  series: number[];
  savings_series: number[];
}

/** Mirrors `pricing_view::UnpricedModel`. */
export interface UnpricedModel {
  key: string;
  /** The recorded name; empty when none was recorded. */
  model: string;
  reason: UnpricedReason;
  agents: Agent[];
  tokens: number;
}

/** Mirrors `pricing_view::PriceView`. Every amount is an estimate at API list price, in
 * US dollars; shares and changes are ratios. */
export interface PriceView {
  enabled: boolean;
  /** A rate table is stored; without one nothing is priced. */
  has_rates: boolean;
  status: PriceStatus;
  range: PriceRange;
  days: number;
  hourly: boolean;
  step: "hour" | "day";
  total_usd: number;
  /** Cache-read tokens × (input rate − cache-read rate), already in the estimate. */
  cache_savings_usd: number;
  /** The same tokens at the uncached list price. */
  list_usd: number;
  /** Savings ÷ list price; null without priced tokens. */
  savings_share: number | null;
  split: PriceSplit;
  priced_tokens: number;
  unpriced_tokens: number;
  /** Unpriced ÷ every token in the period. */
  unpriced_share: number;
  previous: PricePrevious | null;
  buckets: PriceBucket[];
  chart_models: PriceChartModel[];
  /** Priced models beyond `chart_models`, drawn as one band. */
  other_models: number;
  /** Every agent with tokens on disk, hidden ones included, in vendor order. */
  agents: PriceAgent[];
  /** Models without a list price, most tokens first. */
  unpriced: UnpricedModel[];
}

/** Mirrors `usage_view::UsagePayload`. Tokens only; prices are the separate `PriceView`. */
export interface UsagePayload {
  total: string;
  summary: string;
  split: UsageStat[];
  /** Empty when there is nothing to chart. */
  chart_title: string;
  bars: UsageBar[];
  /** The period's agents in vendor order with their totals: legend of the per-agent split. */
  chart_agents: UsagePart[];
  /** Input + output, then cache: legend of the per-kind split. */
  chart_kinds: UsagePart[];
  agents: UsageShare[];
  projects: UsageShare[];
  models: UsageShare[];
  /** Per model provider (DeepSeek, Moonshot AI, …), labelled by Rust. */
  providers: UsageShare[];
  sessions: UsageShare[];
  /** Claude Code and Codex first, then every other agent with sessions; only the one asked for. */
  limits: UsageLimits[];
  /** One line per agent used in the period that keeps no token counts on disk (Cursor). */
  untracked: string[];
}

export interface UsageStat {
  label: string;
  value: string;
  title: string;
}

export interface UsageBar {
  label: string;
  sub: string;
  /** Empty for no use. */
  value: string;
  /** Height relative to the largest bar, 0–100. */
  percent: number;
  title: string;
  current: boolean;
  /** The same tokens per agent, in the order of `chart_agents`. */
  agents: UsagePart[];
  /** The same tokens as input + output, then cache. Empty for no use. */
  kinds: UsagePart[];
}

/** Mirrors `usage_view::Part`: one agent's tokens, or one kind of token. */
export interface UsagePart {
  /** The agent's label, or `fresh` / `cache`. */
  key: string;
  label: string;
  /** Set for an agent part; it picks the colour. */
  agent: Agent | null;
  tokens: number;
  value: string;
}

export interface UsageShare {
  key: string;
  label: string;
  detail: string | null;
  value: string;
  note: string;
  /** Share of the period's total, 0–100. */
  percent: number;
  /** The agent of an agent or session row, for its colour dot. */
  agent: Agent | null;
  /** The same tokens per agent, in vendor order, for a stacked bar. */
  parts: UsagePart[];
}

/** Mirrors `usage_view::Limits`: one tool's last reading, or why there is none. */
export interface UsageLimits {
  agent: Agent;
  title: string;
  /** Empty without a reading. */
  as_of: string;
  /** When the reading was taken (ms since the epoch); null without one. */
  at_ms: number | null;
  stale: string | null;
  /** Empty without a reading. */
  windows: UsageMeter[];
  /** Window keys, closest to its limit first (a window that already reset last); pick the first still in `windows`. */
  closest: string[];
  /** Bars the user hid, in arranged order; the card lists them so each can be shown again. */
  hidden_windows: { key: string; label: string }[];
  /** Why there is no reading; never a made-up 0 %. */
  missing: string | null;
  /** Where the reading came from: `OAuth`, `CLI`, `Web`, `Status line`. */
  source: string | null;
  /** Caveat about the reading, e.g. limited detail. */
  detail: string | null;
  /** Fetch state; only on the Claude Code entry from `get_limits`. */
  fetch: ClaudeFetchStatus | null;
  /** When the tool was last used (ms since the epoch); null when unknown. */
  last_used_ms: number | null;
  /** Unused for a week or more: show one line, meters on click. Decided in Rust. */
  collapsed: boolean;
  /** Free limit resets on hand: `2 free resets · expire Thu 20 Nov`. */
  resets: string | null;
  /** Cursor, and Codex while its reset credits are on: that optional fetch's state. */
  side: SideFetch | null;
  /** Gemini only: the agy CLI needs connecting while the Gemini app is closed; null otherwise. */
  gemini_setup: GeminiSetup | null;
}

/** Mirrors `now_usage::NowUsage` (command `get_now_usage`): today's tokens for Now's "Usage & limits". */
export interface NowUsage {
  /** Tokens counted today (local midnight to now), every kind counted. */
  today: number;
  /** Yesterday's total; null when nothing was recorded before today. */
  yesterday: number | null;
  /** One slot per local hour of today (23 to 25 on a clock change), later hours empty. */
  hours: NowHour[];
  /** Index of the current hour in `hours`. */
  current: number | null;
  /** Agents with tokens today, most first. */
  agents: NowAgent[];
}

/** Mirrors `now_usage::NowHour`. */
export interface NowHour {
  start_ms: number;
  counted: number;
  /** The split by agent, most first, agents with none left out. */
  agents: AgentCount[];
}

/** Mirrors `now_usage::NowAgent`. */
export interface NowAgent {
  agent: Agent;
  /** The id limits rows carry (`limitKey`), to pair the two. */
  key: string;
  label: string;
  counted: number;
  /** Share of today's total, 0–1. */
  share: number;
  /** Tokens per hour of today, aligned with `NowUsage.hours`. */
  series: number[];
}

/** Mirrors `gemini_limits::CliSetup`: why agy cannot read the quota yet. */
export type CliSetup = "missing" | "signed_out";

/** Mirrors `usage_view::GeminiSetup`. */
export interface GeminiSetup {
  reason: CliSetup;
  /** The command to run in Terminal (the agy path, shell-quoted); null when agy was not found. */
  command: string | null;
}

/** Mirrors `vendor_fetch::SideFetch`. */
export interface SideFetch {
  /** Settings turn it on. */
  enabled: boolean;
  refreshing: boolean;
  error: string | null;
  /** Waits for a click, or the app being opened, to read Cursor's key from the Keychain. */
  needs_click: boolean;
  checked_ms: number | null;
}

/** Mirrors `vendor_fetch::VendorFetchStatus` (command `vendor_limits_status`). */
export interface VendorFetchStatus {
  cursor_source: CursorLimitsSource;
  /** Cursor's state database exists, so the App source can look for its sign-in. */
  cursor_app_found: boolean;
  cursor_cookie_saved: boolean;
  /** The App source may read Cursor's key from the macOS Keychain, so that setting applies. */
  cursor_keychain: boolean;
  cursor: SideFetch;
  /** Codex keeps a ChatGPT sign-in file. */
  codex_signed_in: boolean;
  codex_resets: SideFetch;
  /** The Gemini app's Antigravity folder exists on this computer. */
  gemini_app_found: boolean;
  /** The Gemini app's agent server is running now. */
  gemini_app_running: boolean;
  /** A gemini.google.com cookie is saved. */
  gemini_cookie_saved: boolean;
  /** The Gemini app source's fetch state. */
  gemini_local: SideFetch;
  /** The gemini.google.com source's fetch state. */
  gemini_web: SideFetch;
  /** The `agy` CLI that ships with the Gemini app was found. */
  gemini_cli_found: boolean;
  /** The CLI source's fetch state. */
  gemini_cli: SideFetch;
  /** Where agy was found, for the Connect CLI steps. */
  gemini_agy_path: string | null;
  /** Why the last agy run could not read the quota; cleared once agy or the app answers. */
  gemini_cli_setup: CliSetup | null;
}

/** Mirrors `claude_fetch::Attempt`. */
export interface LimitsAttempt {
  source: "relay" | "oauth" | "web" | "cli";
  error: string | null;
}

/** Mirrors `yardmaster_agents::claude_limits::ClaudeSetup`. */
export type ClaudeSetup = "signed_out" | "no_sign_in";

/** Mirrors `claude_fetch::ClaudeFetchStatus` (command `claude_limits_status`). */
export interface ClaudeFetchStatus {
  source: LimitsSource;
  refreshing: boolean;
  error: string | null;
  attempts: LimitsAttempt[];
  /** The Keychain is read only on a click; the button reads "Read sign-in". */
  needs_click: boolean;
  checked_ms: number | null;
  session_key_saved: boolean;
  cli_found: boolean;
  credentials_file: boolean;
  /** The macOS Keychain applies (show the Keychain setting only then). */
  keychain: boolean;
  token_held: boolean;
  /** Set when no source answered and Claude Code needs the user to sign in. */
  setup: ClaudeSetup | null;
}

/** Mirrors `usage_view::Pace`. */
export interface Pace {
  /** `12% in deficit`. */
  label: string;
  /** `Runs out in 1h 20m`. */
  detail: string;
  deficit: boolean;
  /** Where an even spread would be now, 0–100, in the bar's own terms (used, or left): the pace tick. */
  marker: number;
}

/** Mirrors `relay::RelayStatus` (command `limits_relay`). */
export interface RelayStatus {
  /** Line to add to an existing statusLine script, after `input=$(cat)`. */
  script_line: string;
  /** statusLine command for users who have none yet. */
  command: string;
  /** `Last reading 14:23 · 5h 13% · 7d 12%` or `No reading yet`. */
  last: string;
  connected: boolean;
  /** Claude Code's status line already hands its input to a relay. */
  installed: boolean;
}

export interface UsageMeter {
  /** Stable id inside the card: window minutes (or `usage`), then `:<scope>`: `300`, `10080:Fable`. */
  key: string;
  label: string;
  /** `Weekly · Fable`, `5 h window`: the name a one-line limit uses. */
  short: string;
  used: string;
  /** Percent used, not clamped (120 past the limit). Colour and words only; draw with `fill`. */
  percent: number;
  /** 0–100: how full to draw the bar or ring (used or left, matching `used`). */
  fill: number;
  pace: Pace | null;
  reset: string;
  reset_since: boolean;
  /** The reset as a local clock time, `14:00`, `Mon 09:00`, `3 Jan`; null when unknown or past. */
  reset_clock: string | null;
  /** When the window resets (ms since the epoch), when reported. */
  resets_at_ms: number | null;
  /** Mirrors `usage_view::Level`: under 75 %, 75–89 %, 90 % and up. */
  level: Level;
  /** `Near limit` / `At limit` / `Over limit`; null under 75 %. */
  level_label: string | null;
}

export type Level = "ok" | "near" | "over";

/* --- agent config (yardmaster-agents::config, app `config_view.rs`) ------------------------ */
/* Named `AgentConfig*` here because `Config` / `ConfigPayload` above are the app's own settings. */

export type ConfigScope = "user" | "project" | "local";

/** Mirrors `config_view::ConfigRequest` (command `get_agent_config`). */
export interface AgentConfigRequest {
  agent?: KnownAgentId;
}

/** Mirrors `config_view::ConfigPayload`. */
export interface AgentConfigPayload {
  summary: string;
  warnings: number;
  findings: ConfigFinding[];
  mcp: ConfigMcp[];
  skill_hosts: string[];
  skill_columns: ConfigSkillColumn[];
  skill_legend: ConfigSkillLegend[];
  skills: ConfigSkill[];
  rules: ConfigRule[];
  drift: ConfigDrift[];
  hooks: ConfigHook[];
  permissions: ConfigPermissionGroup[];
  files: ConfigFile[];
  projects: number;
  /** What every session starts with, per project (an estimate). */
  budgets: ConfigBudget[];
}

/** Mirrors `config_view::BudgetRow`. */
export interface ConfigBudget {
  key: string;
  project: string;
  /** Agents that start with the same things are one group. */
  groups: ConfigBudgetGroup[];
}

/** Mirrors `config_view::BudgetGroup`. */
export interface ConfigBudgetGroup {
  agents: string[];
  /** The agents themselves, for their marks. */
  agent_ids: Agent[];
  total_tokens: number;
  /** `~4.2k tokens + 3 MCP servers, not counted`. */
  label: string;
  /** `~4.2k tokens`. */
  total_label: string;
  /** `rules ~2.1k, skills ~1.4k`. */
  parts: string;
  /** The sized parts, largest first; one bar segment each. */
  components: ConfigBudgetComponent[];
  /** `+ 3 MCP servers, not sized`, or null without servers. */
  mcp_note: string | null;
  /** The enabled servers' names (not sized: their tool schemas are not on disk). */
  servers: string[];
  rules: ConfigBudgetRule[];
  skills: number;
  mcp_servers: number;
}

/** Mirrors `config_view::BudgetComponent`. */
export interface ConfigBudgetComponent {
  /** Picks the series colour: rules = series-1, skills = series-2. */
  key: "rules" | "skills";
  /** `Rule files`, `Skills index`. */
  label: string;
  tokens: number;
  /** `~2.1k`. */
  value: string;
  /** `3 files`, `41 skills`. */
  note: string;
  /** Largest first, at most 12. */
  items: ConfigBudgetItem[];
  /** `and 12 more, ~1.1k`, when items were left out. */
  more: string | null;
}

/** Mirrors `config_view::BudgetItem`. */
export interface ConfigBudgetItem {
  /** Tilde path of the rule file, or the skill's name. */
  label: string;
  /** `global`, `parent folder`, `project` for a rule file; empty for a skill. */
  detail: string;
  path: string | null;
  tokens: number;
  /** `~2.1k`. */
  value: string;
}

/** Mirrors `config_view::BudgetRuleRow`. */
export interface ConfigBudgetRule {
  file: string;
  path: string;
  kind: string;
  /** `global`, `parent folder`, or `this project`. */
  source: string;
  /** `~2.1k tokens`. */
  tokens: string;
}

/** Mirrors `config_view::UsagePayload` (command `get_config_usage`). */
export interface ConfigUsage {
  days: number;
  /** `412 transcripts, 1.2 GB, 6 s`. */
  note: string;
  mcp: ConfigUsageRow[];
  /** One row per MCP server row of the Config view, matched by `identity`. */
  mcp_groups: ConfigMcpUsage[];
  skills: ConfigUsageRow[];
}

/** Mirrors `config_view::McpUsageRow`. */
export interface ConfigMcpUsage {
  /** As `ConfigMcp.identity`. */
  identity: string;
  count: number;
  /** `Used 14 times in 30 days`, `Used once in 30 days`, `Not used in 30 days`. */
  label: string;
  /** `Last 3 Nov 2026`, or empty. */
  last_used: string;
}

/** Mirrors `config_view::UsageRow`. */
export interface ConfigUsageRow {
  agent: string;
  name: string;
  count: number;
  /** `used 14 times`, `used once`, `not used in 30 days`. */
  label: string;
  /** `Last 3 Nov 2026`, or empty. */
  last_used: string;
}

export interface ConfigFinding {
  key: string;
  severity: "warn" | "info";
  code: string;
  agent: string | null;
  message: string;
  /** The exact setting text to remove from the file, for broad permissions. */
  copy_line: string | null;
  file: string;
  path: string;
  scope: ConfigScope;
  project: string | null;
  /** The Config section the finding is about; null when the view has none for it. */
  section: "mcp" | "skills" | "rules" | "hooks" | "permissions" | null;
  /**
   * The row inside that section: a rule's or hook's `key`, a permission group's `key`, a
   * skill's file path; null means the whole section.
   */
  target: string | null;
}

export interface ConfigMcp {
  key: string;
  name: string;
  /** What `checkMcpServers` is given to pick this group. */
  identity: string;
  how: string;
  kind: "stdio" | "http" | "sse" | "unknown";
  /** `Runs a local command (stdio)`, `Remote server over HTTP`, …: the transport icon's tooltip. */
  kind_label: string;
  agents: ConfigMcpMember[];
  /** `on` (every agent in view has it switched on), `partly`, or `off`. */
  state: "on" | "partly" | "off";
  /** `On in 2 agents`, `On in Claude Code, off in Codex`. */
  state_label: string;
  missing: string[];
  /** The same agents, to pass to `planMcpCopy` as `to`. */
  missing_ids: Agent[];
  /** The entry a copy starts from, to pass as `from`. */
  copy_from: Agent | null;
  /** `Add to Codex, Gemini CLI…`, when some agent lacks it. */
  copy_label: string | null;
  /** What the copy does, for its tooltip. */
  copy_note: string | null;
}

export interface ConfigMcpMember {
  agent: string;
  /** The agent itself, to pass back to the write commands. */
  agent_id: Agent;
  scope: ConfigScope;
  enabled: boolean;
  secret: boolean;
  file: string;
  path: string;
  /** `global · ~/.claude.json · off · secret in file`. */
  detail: string;
}

export interface ConfigSkill {
  key: string;
  name: string;
  description: string | null;
  canonical: boolean;
  cells: ConfigSkillCell[];
  projects: string[];
  /**
   * What is wrong with its SKILL.md against the Agent Skills spec, for the files in view.
   * Rust always sends it (empty when valid); optional only so the browser mock need not.
   */
  problems: ConfigSkillProblem[];
}

/** Mirrors `config_view::SkillProblemRow`. */
export interface ConfigSkillProblem {
  /** `no_front_matter`, `no_name`, `bad_name`, `name_mismatch`, `no_description`, `long_description`, `long_body`. */
  code: string;
  detail: string;
  /** Tilde path of the SKILL.md. */
  file: string;
  path: string;
}

export interface ConfigSkillCell {
  agent: string;
  /** The agent itself, to pass back to the write commands. */
  agent_id: Agent;
  state: SkillCellState;
  /** The word the cell shows, decided in Rust. */
  label: string;
  /** One sentence for the tooltip. */
  detail: string;
  path: string | null;
}

export type SkillCellState = "link" | "shared" | "copy" | "stale" | "own" | "none" | "unsupported";

/** Mirrors `config_view::SkillColumn`. */
export interface ConfigSkillColumn {
  agent: string;
  agent_id: Agent;
  can_link: boolean;
  reads_shared: boolean;
}

/** Mirrors `config_view::SkillLegend`. */
export interface ConfigSkillLegend {
  state: SkillCellState;
  label: string;
  detail: string;
}

/** Mirrors `skill_view::SkillDetail` (command `get_skill_detail`). */
export interface SkillDetail {
  name: string;
  description: string | null;
  folder: string;
  /** SKILL.md without its front matter. */
  markdown: string;
  truncated: boolean;
  front_matter: { key: string; value: string }[];
  files: { path: string; size: string }[];
  total: string;
  /** `~1.1k tokens`, an estimate. */
  tokens: string;
  /** What its listing adds to every session. */
  index_tokens: string;
  loaded_by: {
    agent: string;
    agent_id: Agent;
    scope: string;
    state: SkillCellState;
    label: string;
    detail: string;
    path: string;
  }[];
  problems: ConfigSkillProblem[];
}

/** Mirrors `yardmaster_agents::skill_search::SkillRepo`. */
export interface SkillRepo {
  name: string;
  description: string | null;
  stars: number;
  stars_label: string;
  updated: string | null;
}

export interface ConfigRule {
  key: string;
  file: string;
  path: string;
  kind: string;
  readers: string[];
  lines: number;
  size: string;
  /** Estimated tokens (characters / 4). */
  tokens: number;
  /** `~2.1k tokens`, an estimate. */
  tokens_label: string;
  /** `every project`, a project, or `~/a and 2 more`. */
  loaded_in: string;
  /** `adds ~2.1k tokens to every session in ~/code/app`. */
  adds: string;
  scope: ConfigScope;
  project: string | null;
  modified: string;
  imports: string[];
  link_to: string | null;
  /** Yardmaster can edit it: a plain CLAUDE.md, AGENTS.md, or GEMINI.md of at most 1 MiB. */
  editable: boolean;
  /** The agents that load it, for their marks. */
  reader_ids: Agent[];
  /** `global`, or `project · ~/code/app`. */
  scope_label: string;
  /** How it relates to its drift partner, when it has one. */
  drift: ConfigRuleDrift | null;
}

/** Mirrors `config_view::RuleDrift`. */
export interface ConfigRuleDrift {
  state: "same" | "linked" | "imported" | "different";
  /** `Differs from AGENTS.md`, `Imports AGENTS.md`, … */
  label: string;
}

export interface ConfigDrift {
  key: string;
  project: string | null;
  /** Absolute path of the first file, to pass to `planDriftFix`. */
  path: string;
  left: string;
  right: string;
  state: "same" | "linked" | "imported" | "different";
  label: string;
  /** The first file can become an import of the second (identical or different). */
  fixable: boolean;
}

export interface ConfigHook {
  key: string;
  agent: string;
  /** The agent itself, for its mark. */
  agent_id: Agent;
  event: string;
  /** When it runs, in plain words: `before every shell command`. */
  when: string;
  matcher: string | null;
  kind: string;
  command: string | null;
  timeout: string | null;
  scope: ConfigScope;
  /** `global`, or `project · ~/code/app`. */
  scope_label: string;
  project: string | null;
  file: string;
  path: string;
  /** Quiet warnings read from its event and command; Yardmaster never edits hooks. */
  flags: ConfigHookFlag[];
}

/** Mirrors `yardmaster_agents::config::hooks::HookFlagKind`. */
export type HookFlagKind =
  | "destructive"
  | "pipe_to_shell"
  | "network"
  | "writes_outside"
  | "every_tool_call"
  | "missing_script";

/** Mirrors `config_view::HookFlagRow`. */
export interface ConfigHookFlag {
  kind: HookFlagKind;
  /** `network`, `writes outside`, … */
  label: string;
  /** `talks to the network (curl)`. */
  reason: string;
}

/** Mirrors `config_view::PermissionGroup`: one agent's permission settings. */
export interface ConfigPermissionGroup {
  /** Also what a finding's `target` names. */
  key: string;
  agent: string;
  agent_id: Agent;
  /** `41 allow · 3 ask · defaultMode default`. */
  summary: string;
  risky: boolean;
  /** The sentences of the warnings that make it risky. */
  warnings: string[];
  sections: ConfigPermissionSection[];
  /** Folder-trust records, one per project. */
  trust: ConfigPermission[];
  /** `31 trusted, 5 not`; empty when there are none. */
  trust_summary: string;
}

/** Mirrors `config_view::PermissionSection`: one file (and project) of one agent. */
export interface ConfigPermissionSection {
  key: string;
  scope: ConfigScope;
  /** `global`, `project · ~/code/app`, `local · ~/code/app`. */
  label: string;
  file: string;
  path: string;
  /** `3 settings`. */
  count: string;
  rows: ConfigPermission[];
}

export interface ConfigPermission {
  key: string;
  agent: string;
  setting: string;
  values: string[];
  scope: ConfigScope;
  project: string | null;
  file: string;
  path: string;
}

export interface ConfigFile {
  key: string;
  file: string;
  path: string;
  agent: string;
  scope: ConfigScope;
  project: string | null;
  size: string;
  problem: string | null;
}

/* --- writing config (yardmaster-agents::write, app `write_view.rs`) -------------------------- */

/** Mirrors `mcp_view::McpOverview` (command `get_mcp_overview`): Yardmaster's own MCP server in the agents. */
export interface McpOverview {
  /** The command line agents will run. */
  command: string;
  /** Why agents cannot be pointed at it; connecting is off while set. */
  problem: string | null;
  /** The JSON an agent without an add command takes by hand. */
  snippet: string;
  agents: McpAgentRow[];
  tools: McpToolRow[];
}

/** Mirrors `mcp_view::McpAgentRow`. */
export interface McpAgentRow {
  agent: string;
  agent_id: Agent;
  state: "connected" | "broken" | "taken" | "missing";
  label: string;
  command: string | null;
  file: string | null;
  /** Yardmaster can add it with the agent's own `mcp add`. */
  can_add: boolean;
  /** Yardmaster can remove it with the agent's own `mcp remove`. */
  can_remove: boolean;
  /** Where to add or remove it by hand, for what the agent has no command for. */
  manual: string | null;
}

/** Mirrors `mcp_view::McpToolRow`. */
export interface McpToolRow {
  name: string;
  summary: string;
  read_only: boolean;
  destructive: boolean;
  enabled: boolean;
}

/** Mirrors `mcp_view::McpTestResult` (command `test_mcp_server`). */
export interface McpTestResult {
  outcome: HealthOutcome;
  label: string;
  summary: string;
  tool_count: number;
  server: string | null;
  elapsed: string;
  detail: string;
}

/** Mirrors `write_view::McpCopyRequest` (command `plan_mcp_copy`). */
export interface McpCopyRequest {
  name: string;
  /** The agent whose entry is copied; any agent when null. */
  from: Agent | null;
  /** The agents to copy to; every installed agent that lacks it when empty. */
  to: Agent[];
}

/** Mirrors `write_view::SkillLinkRequest` (command `plan_skill_links`). */
export interface SkillLinkRequest {
  /** Skill folder names; every skill in `~/.agents/skills` when empty. */
  names: string[];
  /** The agents to link into (or unlink from); every agent with a user-level skills folder when empty. */
  agents: Agent[];
  /** Remove links instead of making them. */
  unlink: boolean;
}

/** Mirrors `write_view::WritePreview`; `plan_id` applies exactly this plan. */
export interface WritePreview {
  plan_id: number;
  /** `Copy figma to other agents`, `Link 3 skills`, `Unlink avoid-ai-writing`. */
  title: string;
  /** Steps that change something. */
  writes: number;
  /** What will change first, then what is refused, then what is already in place. */
  steps: WriteStepRow[];
  /** What a skill install or a rule change shows beyond its one step; null for the others. */
  extra: PreviewExtra | null;
}

/** Mirrors `write_view::PreviewExtra` (serde tag `type`). */
export type PreviewExtra =
  | ({ type: "skill_install" } & SkillInstallView)
  | ({ type: "skill_update" } & SkillUpdateView)
  | ({ type: "skill_updates" } & SkillUpdatesView)
  | ({ type: "rule_edit" } & RuleEditView);

/** Mirrors `write_view::SkillUpdateView`. */
export interface SkillUpdateView {
  /** The folder name in `~/.agents/skills`. */
  name: string;
  /** The apply button: `Update pdf`. */
  apply: string;
  /** `anthropics/skills/skills/pdf`. */
  source: string;
  /** `Installed by Yardmaster` or `Installed by the skills CLI`. */
  recorded_by: string;
  /** `a1b2c3d → e4f5a6b`, or `→ e4f5a6b` when the installed commit is not known. */
  commits: string;
  /** `2 changed · 1 added · 1 removed · 3 unchanged`. */
  headline: string;
  /** The folder was edited since it was installed. */
  warning: string | null;
  /** Tilde path where the installed version moves. */
  backup: string;
  files: SkillChangeView[];
  /** What is wrong with the new SKILL.md against the Agent Skills specification. */
  problems: string[];
  /** The SKILL.md diff (empty when it did not change). */
  diff: DiffRowView[];
}

/** Mirrors `write_view::SkillUpdatesView`. */
export interface SkillUpdatesView {
  /** The apply button: `Update 2 skills`. */
  apply: string;
  /** Tilde path where the installed versions move. */
  backup: string;
  /** One entry per planned skill (writable first, then refused, then skipped). */
  items: SkillUpdateItemView[];
}

/** Mirrors `write_view::SkillUpdateItemView`. */
export interface SkillUpdateItemView {
  key: string;
  kind: "write" | "skip" | "refuse";
  detail: string;
  view: SkillUpdateView;
}

/** Mirrors `write_view::SkillChangeView`. */
export interface SkillChangeView {
  path: string;
  change: "added" | "changed" | "removed";
  /** Size of the new version; empty for a removed file. */
  size: string;
}

/** Mirrors `write_view::SkillSourceView` (command `skill_sources`, no network). */
export interface SkillSourceView {
  name: string;
  /** `anthropics/skills/skills/pdf`. */
  source: string;
  recorded_by: string;
  /** The folder was edited since it was installed. */
  modified: boolean;
}

/** Mirrors `write_view::SkillUpdateRow` (command `check_skill_updates`). */
export interface SkillUpdateRow {
  name: string;
  state: "current" | "available" | "unknown";
  /** `Up to date`, `Update available`, or `Could not check`. */
  label: string;
  /** Why it could not be checked, and whether it was edited by hand. */
  note: string | null;
}

/** Mirrors `commands::SkillNamesRequest` (command `check_skill_updates`). */
export interface SkillNamesRequest {
  /** Folder names; every skill with a known source when empty. */
  names: string[];
}

/** Mirrors `write_view::SkillInstallView`. */
export interface SkillInstallView {
  /** The apply button: `Install pdf`. */
  apply: string;
  /** `anthropics/skills/pdf`. */
  source: string;
  /** First 7 characters of the commit that was read. */
  commit: string;
  name: string;
  description: string | null;
  /** Tilde path of the folder that would be created. */
  target: string;
  /** `6 files · 14.2 KB`. */
  size: string;
  files: SkillFileView[];
  /** What is wrong with its SKILL.md against the Agent Skills specification. */
  problems: string[];
  /** Other skills the repository has. */
  others: string[];
  skill_md: string;
  skill_md_truncated: boolean;
}

/** Mirrors `write_view::SkillFileView`. */
export interface SkillFileView {
  path: string;
  /** `1.2 KB`. */
  size: string;
  executable: boolean;
}

/** Mirrors `write_view::RuleEditView`. */
export interface RuleEditView {
  /** The apply button: `Save CLAUDE.md`, `Replace with @AGENTS.md`. */
  apply: string;
  file: string;
  project: string | null;
  /** `Loaded by Claude Code.` */
  readers: string;
  change: "edit" | "drift_fix" | "restore" | "status_line" | "permissions";
  /** `CLAUDE.md becomes @AGENTS.md`, `3 added, 1 removed`, `No changes`. */
  headline: string;
  /** A drift fix that stops some lines loading. */
  warning: string | null;
  /** Where the current file is copied first. */
  backup: string;
  added: number;
  removed: number;
  diff: DiffRowView[];
}

/** Mirrors `write_view::DiffRowView`. */
export interface DiffRowView {
  tag: "context" | "add" | "remove" | "gap";
  old: number | null;
  new: number | null;
  text: string;
}

/** Mirrors `write_view::SkillInstallRequest` (command `plan_skill_install`). */
export interface SkillInstallRequest {
  /** `owner/repo`, `owner/repo/skill`, either with `@ref`, or a github.com address. */
  spec: string;
}

/** Mirrors `write_view::RulePathRequest` (commands `read_rule_file`, `plan_drift_fix`). */
export interface RulePathRequest {
  path: string;
}

/** Mirrors `write_view::RuleEditRequest` (command `plan_rule_edit`). */
export interface RuleEditRequest {
  path: string;
  /** The whole new text. */
  text: string;
}

/** Mirrors `write_view::RuleRestoreRequest` (command `plan_rule_restore`). */
export interface RuleRestoreRequest {
  path: string;
  /** `RuleBackupRow.name`. */
  backup: string;
}

/** Mirrors `write_view::RuleBackupsPayload` (command `list_rule_backups`). */
export interface RuleBackupsPayload {
  /** Tilde path of the rule file. */
  file: string;
  /** Tilde path of the backup folder. */
  folder: string;
  /** Newest first, at most 20. */
  rows: RuleBackupRow[];
  note: string;
}

/** Mirrors `write_view::RuleBackupRow`. */
export interface RuleBackupRow {
  /** The backup's file name, to pass back to `planRuleRestore`. */
  name: string;
  /** `3 Nov 2026, 14:02`. */
  taken: string;
  /** `1.2 KB`. */
  size: string;
  /** `Restoring adds 2 lines, removes 1`, or `Same as the file now`. */
  change: string;
  /** Restoring would change nothing. */
  same: boolean;
}

/** Mirrors `write_view::RuleDocument`. */
export interface RuleDocument {
  path: string;
  file: string;
  kind: string;
  /** `Loaded by Claude Code.` */
  readers: string;
  text: string;
}

/** Mirrors `health_view::HealthRequest` (command `check_mcp_servers`). */
export interface HealthRequest {
  /** `ConfigMcp.identity` of each group to check. */
  identities: string[];
}

/** Mirrors `health_view::HealthPayload`. */
export interface HealthPayload {
  rows: HealthRow[];
}

export type HealthOutcome = "ok" | "needs_sign_in" | "failed" | "timed_out" | "not_checked";

/** Mirrors `health_view::HealthRow`. */
export interface HealthRow {
  identity: string;
  outcome: HealthOutcome;
  /** `ok`, `needs sign-in`, `failed`, `timed out`, `not checked`. */
  label: string;
  /** `ok · 12 tools · 340 ms · figma 1.2.0`, `needs sign-in`, `failed: …`. */
  summary: string;
  /** The agent whose entry was checked. */
  agent: string;
  file: string;
  transport: string;
  /** The command line or URL, redacted. */
  target: string;
  server: string | null;
  protocol: string | null;
  tools: string[];
  more_tools: boolean;
  elapsed: string;
  detail: string;
}

/** Mirrors `write_view::WriteStepRow`. */
export interface WriteStepRow {
  key: string;
  agent: string;
  item: string;
  kind: "write" | "skip" | "refuse";
  /** For a write: the exact command or link. Otherwise why not. */
  detail: string;
}

/** Mirrors `write_view::WriteResult`. */
export interface WriteResult {
  done: number;
  failed: number;
  /** `2 done, 1 failed`, or `Nothing changed`. */
  summary: string;
  rows: WriteResultRow[];
}

/** Mirrors `write_view::WriteResultRow`. */
export interface WriteResultRow {
  key: string;
  agent: string;
  item: string;
  outcome: "done" | "skipped" | "refused" | "failed";
  /** What was written, or why not. */
  detail: string;
}

/* --- hygiene (yardmaster-agents::hygiene, app `hygiene_view.rs`) ----------------------- */

/** Mirrors `hygiene_view::SecretsRequest` (command `scan_secrets`). */
export interface SecretsRequest {
  agent?: KnownAgentId;
}

/** Mirrors `yardmaster_agents::hygiene::Risk` (serde snake_case). */
export type RiskKind =
  | "destructive"
  | "privileged"
  | "pipe_to_shell"
  | "network"
  | "install"
  | "git_rewrite"
  | "secrets_file"
  | "outside_project";

/** Mirrors `hygiene_view::RisksRequest` (command `list_risks`). */
export interface RisksRequest {
  /** Window; Rust treats 0 as 7. */
  days: 1 | 7 | 30;
  risk?: RiskKind;
  agent?: SecretsRequest["agent"];
  /** A `RiskFacet.value` from `projects`. */
  project?: string;
}

/** Mirrors `hygiene_view::RiskFacet`: one filter choice. */
export interface RiskFacet {
  value: string;
  label: string;
  detail: string | null;
  count: number;
}

/** Mirrors `hygiene_view::RiskRowView`. */
export interface RiskRowView {
  /** `agent:id#index`, React key. */
  key: string;
  /** What `auditSession` takes. */
  session_key: string;
  session_label: string;
  /** Action index in that session's audit (`ActionRow.index`). */
  index: number;
  agent: string;
  project: string;
  folder: string | null;
  kind: string;
  tool: string;
  /** Masked command, path, or URL, else the tool name. */
  detail: string;
  risks: string[];
  /** Times the session did exactly this in the window. */
  count: number;
  when: string;
  age: string;
  /** When it ran (ms since the epoch), for per-day counts; null when no time was recorded. */
  at_ms: number | null;
}

/** Mirrors `hygiene_view::RisksPayload`. */
export interface RisksPayload {
  summary: string;
  detail: string;
  days: number;
  /** Newest first, at most 500. */
  rows: RiskRowView[];
  /** Matching rows not sent. */
  more: number;
  /** Counts ignore the risk filter. */
  risks: RiskFacet[];
  /** Counts ignore the agent filter. */
  agents: RiskFacet[];
  /** Counts ignore the project filter. */
  projects: RiskFacet[];
  notes: string[];
}

/** Mirrors `hygiene_view::ScanStatus`: the stored scan record, for the Secrets header. */
export interface ScanStatus {
  /** `Last scheduled scan Wed 3 Dec 10:42 · 2 new since the scan before`; null before any full scan. */
  last: string | null;
  /** `Scheduled: daily · next in about 5 h` or `Scheduled scans are off`. */
  schedule: string;
  /** A full scan (scheduled or Scan now) is running. */
  running: boolean;
}

/** Mirrors `hygiene_view::SecretsPayload`. */
export interface SecretsPayload {
  /** `12 credentials in 291 places`. */
  summary: string;
  /** `786 MB in 1,297 files · 1.5 s`. */
  detail: string;
  /** High-confidence groups. */
  high: number;
  groups: SecretGroupRow[];
  notes: string[];
  /** The stored scan record, fresher than a status loaded earlier. */
  status: ScanStatus;
}

/** Mirrors `hygiene_view::SecretGroupRow`. */
export interface SecretGroupRow {
  key: string;
  /** The scanner's fingerprint of the value: a hash, never the value. */
  fingerprint: string;
  /** `known token`, `private key`, … */
  kind: string;
  label: string;
  key_name: string | null;
  confidence: "high" | "medium";
  /** First seen since the scan before the latest scheduled scan. */
  is_new: boolean;
  places: number;
  sessions: number;
  files: number;
  /** The first places, capped; `more` counts the rest. */
  hits: SecretHitRow[];
  more: number;
  /** Every chat (`agent:id`) with a hit in this group, listed or not, each once. */
  session_keys: string[];
}

/** Mirrors `hygiene_view::SecretHitRow`. */
export interface SecretHitRow {
  key: string;
  /** `prompt`, `tool output`, `file`, `config`, … */
  where: string;
  file: string;
  /** Absolute path. */
  path: string;
  line: number;
  /** `agent:id`, the same key as the History row. */
  session_key: string | null;
  session_label: string | null;
  /** The line with the credential masked. */
  preview: string;
}

/** Mirrors `hygiene_view::Stat`. */
export interface HygieneStat {
  label: string;
  value: string;
}

/** Mirrors `hygiene_view::AuditPayload` (command `audit_session`). */
export interface AuditPayload {
  /** `Codex · ~/project · 12 turns`. */
  header: string;
  title: string;
  counts: HygieneStat[];
  risky: ActionRow[];
  actions: ActionRow[];
  commands: CommandRow[];
  files_written: string[];
  files_read: string[];
  urls: string[];
}

/** Mirrors `hygiene_view::ActionRow`. */
export interface ActionRow {
  key: string;
  index: number;
  /** `HH:MM`, or empty. */
  time: string;
  kind: string;
  tool: string;
  detail: string | null;
  risks: string[];
}

/** Mirrors `hygiene_view::CommandRow`. */
export interface CommandRow {
  text: string;
  count: number;
}

/** Mirrors `space_view::DiskView`: the volume holding the home folder. */
export interface DiskView {
  name: string;
  total: number;
  available: number;
  /** Free bytes alone (`71.2 GB`). */
  free: string;
  /** `71.2 GB free`. */
  free_label: string;
  total_label: string;
  /** Used share, 0 to 1. */
  used_share: number;
  /** Less than 15 % free. */
  low: boolean;
}

export type SpaceClass = "safe" | "review" | "elsewhere";

/** Mirrors `space_view::TargetRow`: one target in a Reclaim list. */
export interface TargetRow {
  id: string;
  name: string;
  /** Group slug (`package_caches`). */
  group: string;
  class: SpaceClass;
  class_label: string;
  bytes: number;
  size: string;
  /** Bytes of its safe, not-kept items. */
  safe_bytes: number;
  /** Bytes that moving it frees once the Trash is emptied. */
  frees: number;
  items: number;
  meta: string;
  /** Bytes relative to the largest target, 0 to 1. */
  share: number;
  /** Program of its owner's cleanup command (`xcrun`), for a `via` tag; null without one. */
  via: string | null;
}

/** Mirrors `space_view::StartHere`: the biggest safe win. */
export interface StartHere {
  target: TargetRow;
  why: string;
}

/** Mirrors `space_view::GroupView`: one group of targets, largest first. */
export interface GroupView {
  id: string;
  label: string;
  bytes: number;
  size: string;
  /** Bytes of its safe targets' safe items. */
  safe: number;
  safe_label: string;
  /** Its safe targets with something to move: the group's clean selection. */
  safe_targets: string[];
  targets: TargetRow[];
}

/** Mirrors `space_view::Suggestion`: one entry of the ranked list. */
export interface Suggestion {
  target: TargetRow;
  /** `clean`: preview its safe items; `review`/`elsewhere`: open its page. */
  action: "clean" | "review" | "elsewhere";
  headline: string;
  why: string;
  /** What happens when the target goes (`When it goes: …`). */
  after: string;
}

/** Mirrors `space_view::DrillRow`: one row behind an overview number. */
export interface DrillRow {
  /** The target it opens. */
  target: string | null;
  /** Opens the Trash page. */
  trash: boolean;
  /** Its safe items can be cleaned from here, through the preview. */
  cleanable: boolean;
  label: string;
  meta: string;
  bytes: number;
  size: string;
  /** 0 to 1. */
  share: number;
}

/** Mirrors `space_view::Drill`: what stands behind the overview's numbers. */
export interface Drill {
  safe: DrillRow[];
  review: DrillRow[];
  free: DrillRow[];
}

/** Mirrors `space_view::SpacePayload`: the Reclaim overview. */
export interface SpacePayload {
  /** When the scan started, Unix ms; 0 before the first scan. */
  measured_at_ms: number;
  measured: string;
  scanning: boolean;
  disk: DiskView | null;
  safe: number;
  review: number;
  elsewhere: number;
  total: number;
  trash: number;
  safe_label: string;
  review_label: string;
  elsewhere_label: string;
  total_label: string;
  trash_label: string;
  /** What Yardmaster moved still takes room until the Trash is emptied; null when nothing of it is there. */
  trash_note: string | null;
  summary: string;
  /** What Yardmaster moved to the Trash over time. */
  freed: Freed;
  quick_clean: string | null;
  start_here: StartHere | null;
  /** Ranked: safe wins, then old items to review, then owner commands; at most 8. */
  suggestions: Suggestion[];
  drill: Drill;
  groups: GroupView[];
}

/** Mirrors `space_view::HandoffView`: where to clean a target up elsewhere. */
export interface HandoffView {
  command: string | null;
  app: string | null;
  how: string;
  /** Yardmaster can run `command` after a preview (simctl delete unavailable, simctl runtime delete, pnpm store prune). */
  runnable: boolean;
}

/** Mirrors `space_view::OwnerItemRow`: one thing an owner command removes. */
export interface OwnerItemRow {
  /** The owner's id (a runtime's UUID); sent back as a pick. */
  id: string;
  label: string;
  path: string | null;
  size: string;
  bytes: number;
  /** One short phrase for its row ("3 simulators use it"). */
  note: string | null;
  /** Why it cannot be picked; null when it can. */
  blocked: string | null;
}

/** Mirrors `space_view::OwnerPreview`: the dry run of an owner command. */
export interface OwnerPreview {
  plan_id: number;
  target: string;
  command: string;
  items: OwnerItemRow[];
  store: string | null;
  total: string;
  note: string;
  ready: boolean;
  /** The user ticks items (runtimes) before Run; otherwise the command takes the whole list. */
  picks: boolean;
}

/** Mirrors `space_view::OwnerResult`: a finished owner command. */
export interface OwnerResult {
  result: "done" | "partial" | "refused" | "failed";
  message: string;
  output: string;
}

/** Mirrors `space_view::ItemRow`: one item of a target. */
export interface ItemRow {
  target: string;
  /** The item's main path; sent back as a pick. */
  path: string;
  label: string;
  detail: string;
  class: SpaceClass;
  class_label: string;
  keep: string | null;
  /** Why it is what it is, one short phrase (`Older than iOS 18.2`). */
  note: string | null;
  movable: boolean;
  bytes: number;
  size: string;
  frees: string | null;
  age: string;
  /** Every path that moves with it, with `~`, the main one first. */
  paths: string[];
}

/** Mirrors `space_view::TargetDetail`: one target opened up. */
export interface TargetDetail {
  row: TargetRow;
  about: string;
  after: string;
  handoff: HandoffView | null;
  roots: string[];
  busy: string | null;
  items: ItemRow[];
  more: number;
  movable: number;
  safe_items: number;
}

/** Mirrors `space_view::CleanRow`: one item a clean will move. */
export interface CleanRow {
  target_name: string;
  label: string;
  detail: string;
  class_label: string;
  size: string;
  /** The user confirmed it although it is in use: `Xcode is running`, … (empty otherwise). */
  in_use: string[];
}

/** Mirrors `space_view::InUseConfirm`: the question before moving something that is in use. */
export interface InUseConfirm {
  target: string;
  /** The main path as the plan has it; sent back in `confirmed`. */
  path: string;
  /** `Xcode is running`, `cargo (pid 7) works inside it`, `Written 3 minutes ago`. */
  reasons: string[];
}

/** Mirrors `space_view::RefusedRow`: one item a clean leaves in place. */
export interface RefusedRow {
  target_name: string;
  label: string;
  reason: string;
  size: string;
  /** Set only when the user may still move it by confirming (it is in use, nothing else holds it). */
  confirm: InUseConfirm | null;
}

/** Mirrors `space_view::CleanPreview`: a clean dry run. */
export interface CleanPreview {
  plan_id: number;
  count: number;
  bytes: number;
  size: string;
  frees: string | null;
  items: CleanRow[];
  more: number;
  refused: RefusedRow[];
  refused_more: number;
  trash_dir: string;
  note: string;
}

/** Mirrors `space_view::Freed`: what Yardmaster moved to the Trash, never counting what was put back. */
export interface Freed {
  total: number;
  this_year: number;
  /** `Freed so far 84.0 GB · 31.0 GB this year`, or `Freed so far: none yet`. */
  line: string;
}

/** Mirrors `space_view::MakeRoomPick`: one item a make-room plan would move. */
export interface MakeRoomPick {
  /** Target id and main path: the pick sent to the clean preview. */
  target: string;
  path: string;
  label: string;
  class: SpaceClass;
  class_label: string;
  /** Needs the user's review first. */
  review: boolean;
  /** Counted in the totals. */
  ticked: boolean;
  bytes: number;
  size: string;
  frees: number;
  age: string;
  note: string | null;
}

/** Mirrors `space_view::MakeRoomTarget`: the picks of one target. */
export interface MakeRoomTarget {
  id: string;
  name: string;
  group: string;
  /** What its picks free. */
  size: string;
  review: boolean;
  picks: MakeRoomPick[];
}

/** Mirrors `space_view::MakeRoom`: a plan to reach a free-space goal, safest items first. */
export interface MakeRoom {
  goal: number;
  goal_label: string;
  free_now: number;
  free_now_label: string;
  picked: number;
  picked_label: string;
  free_after: number;
  free_after_label: string;
  fits: boolean;
  /** `Fits` or `Short by 12.0 GB`. */
  verdict: string;
  summary: string;
  count: number;
  review_count: number;
  /** 0 to 1 on one scale: free now, the ticked picks, and the goal's position. */
  free_now_share: number;
  picked_share: number;
  goal_share: number;
  note: string;
  targets: MakeRoomTarget[];
}

/** Mirrors `space_view::TrashItemRow`: one item in a Trash batch. */
export interface TrashItemRow {
  index: number;
  label: string;
  what: string;
  size: string;
  state: "in_trash" | "restored" | "gone" | "unknown";
  state_label: string;
  restorable: boolean;
}

/** Mirrors `space_view::TrashBatchRow`: one move into the Trash. */
export interface TrashBatchRow {
  id: string;
  when: string;
  title: string;
  in_trash: number;
  restorable: boolean;
  items: TrashItemRow[];
}

/** Mirrors `space_view::TrashPayload`: what Yardmaster moved to the Trash. */
export interface TrashPayload {
  bin: string;
  total: number;
  total_label: string;
  batches: TrashBatchRow[];
  notes: string[];
}

/** Mirrors `yardmaster_space::Pick`: one item, named by its target and its main path. */
export interface SpacePick {
  target: string;
  path: string;
}

/** What a clean takes: the safe targets (all, or the listed ones), one target, or picked items. */
export type CleanSelection =
  | { kind: "safe"; targets: string[] | null }
  | { kind: "target"; id: string }
  | { kind: "items"; items: SpacePick[] };

/** Mirrors `yardmaster_space::history::Span`. */
export type GrowthSpan = "30d" | "90d" | "1y";

/** Mirrors `space_view::GrowthBar`: one bar of the growth chart (bytes on its last measured day). */
export interface GrowthBar {
  /** First day of the bucket, `2026-12-04`. */
  key: string;
  /** `Fri` / `Dec`. */
  label: string;
  /** Dense label, `4 Dec`. */
  sub: string;
  /** Hover readout: `Fri 4 Dec · 61.2 GB` or `Fri 4 Dec · not measured`. */
  title: string;
  /** Bytes. */
  safe: number;
  review: number;
  elsewhere: number;
  /** Three sizes, same order: safe, review, elsewhere. */
  value_labels: string[];
  /** Total, `61.2 GB`; empty when not measured. */
  value: string;
  current: boolean;
}

/** Mirrors `space_view::GrowthRow`: a target that grew (or shrank) over the span. */
export interface GrowthRow {
  id: string;
  name: string;
  class: SpaceClass;
  class_label: string;
  /** `+3.1 GB` / `−1.2 GB`. */
  delta: string;
  grew: boolean;
  /** Size now, `9.0 GB`. */
  size: string;
  /** True when the target page exists now (clickable). */
  on_disk: boolean;
}

/** Mirrors `space_view::GrowthPayload`. */
export interface GrowthPayload {
  span: GrowthSpan;
  /** From the first recorded day on; none before the history began. */
  bars: GrowthBar[];
  /** Bars the whole span has (30, 13, 12): the chart keeps that spacing, blank before the first bar. */
  slots: number;
  /** `History starts on 4 Dec` when the history began inside the span; `History starts with the next scan` with none. */
  starts: string | null;
  /** `Dev data grew 4.2 GB since 4 Nov.`; null with fewer than two measured days in the span. */
  summary: string | null;
  /** Shown when history is short. */
  note: string | null;
  /** Largest growth first, at most 5. */
  fastest: GrowthRow[];
}

/** Mirrors `space_view::AutoTarget`: a safe target auto clean may move. */
export interface AutoTarget {
  id: string;
  name: string;
  /** Group label, `Package caches`. */
  group: string;
  /** From the last scan; null when not found on this machine. */
  size: string | null;
  ticked: boolean;
}

/** Mirrors `space_view::AutoPreviewTarget`. */
export interface AutoPreviewTarget {
  id: string;
  name: string;
  /** What the next run would move from it, `1.2 GB`. */
  size: string;
}

/** Mirrors `space_view::AutoPreview`: what the first run found instead of moving it. */
export interface AutoPreview {
  /** `Next run moves about 3.1 GB`. */
  summary: string;
  targets: AutoPreviewTarget[];
}

/** Mirrors `space_view::AutoSkipped`: a target auto clean skips after a restore. */
export interface AutoSkipped {
  id: string;
  name: string;
}

/** Mirrors `space_view::AutoCleanStatus`. */
export interface AutoCleanStatus {
  last: string | null;
  next: string | null;
  /** The plan the next run follows; null while off or when it held nothing. */
  preview: AutoPreview | null;
  /** Targets skipped because the user put one of their items back from the Trash. */
  skipped: AutoSkipped[];
  targets: AutoTarget[];
}

/** Mirrors `yardmaster_agents::write::PermissionEdit`: one permission setting and its new
 * value (one value) or whole list (Claude Code's allow / ask / deny). */
export interface PermissionEdit {
  agent: Agent;
  path: string;
  setting: string;
  values: string[];
}

// ---------------------------------------------------------------------------
// Spotlight (macOS): mirrors `yardmaster_core::SpotlightSettings` and
// `yardmaster_space::spotlight`.

/** The span the impact box sums over. */
export type ImpactRange = "today" | "week" | "month" | "total";

/** Mirrors `yardmaster_core::SpotlightSettings`. */
export interface SpotlightSettings {
  /** The page's main switch. Off by default. */
  enabled: boolean;
  /** Folders (absolute paths) the user chose to keep out. Nothing is chosen by default. */
  chosen: string[];
  /** Folders the user added by hand (listed under "custom"). */
  extra_paths: string[];
  /** Sample Spotlight's processes once a minute for the impact box. On by default. */
  sample: boolean;
  impact_range: ImpactRange;
}

export type SpotlightGroup =
  | "build_output"
  | "dependencies"
  | "editor_data"
  | "agent_data"
  | "package_cache"
  | "toolchain"
  | "local_models"
  | "custom";

export interface SpotlightCandidate {
  /** Absolute path; also the row's id. */
  path: string;
  group: SpotlightGroup;
  label: string;
  /** What writes to it, when known (`cargo build`). */
  writer: string | null;
}

export type SpotlightStatus =
  | "indexed"
  | "not_indexed"
  | "excluded_by_yardmaster"
  | "excluded_by_user"
  | "unknown";

export type SpotlightChange = "exclude" | "include";

export interface SpotlightRow {
  candidate: SpotlightCandidate;
  status: SpotlightStatus;
  /** Items Spotlight holds from it; null when the count failed. */
  indexed: number | null;
  chosen: boolean;
  pending: SpotlightChange | null;
  changes_24h: number | null;
}

export type SpotlightApi =
  | { state: "ready" }
  | { state: "unsupported" }
  | { state: "unavailable"; detail: string };

export interface SpotlightPotential {
  folders: number;
  indexed: number;
  changes_24h: number;
}

export interface SpotlightReport {
  api: SpotlightApi;
  enabled: boolean;
  rows: SpotlightRow[];
  /** The user's own privacy-list entries that are not rows (read-only). */
  others: string[];
  /** Entries Yardmaster recorded that were removed in System Settings. */
  lost: string[];
  potential: SpotlightPotential;
  checked_at_ms: number;
}

export type SpotlightForbidden =
  | "not_absolute"
  | "outside_home"
  | "home"
  | "top_folder"
  | "xcode_archives"
  | "not_a_folder";

export type SpotlightListError =
  | { kind: "run"; detail: string }
  | { kind: "missing" }
  | { kind: "unreadable" }
  | { kind: "bad_path" }
  | { kind: "not_changed" }
  | { kind: "lost_others"; detail: string[] }
  | { kind: "garbled"; detail: string };

export type SpotlightStepError =
  | { kind: "not_chosen" }
  | { kind: "forbidden"; detail: SpotlightForbidden }
  | { kind: "user_entry" }
  | { kind: "not_ours" }
  | { kind: "list"; detail: SpotlightListError }
  | { kind: "record"; detail: string };

export interface SpotlightStep {
  path: string;
  label: string;
  change: SpotlightChange;
  indexed_before: number | null;
}

export interface SpotlightPlan {
  steps: SpotlightStep[];
}

export interface SpotlightStepResult {
  path: string;
  change: SpotlightChange;
  ok: boolean;
  indexed_after: number | null;
  error: SpotlightStepError | null;
}

export interface SpotlightApplyReport {
  results: SpotlightStepResult[];
  forgotten: string[];
}

/** What adding a folder by hand would mean (the Add folder sheet's preview). */
export interface SpotlightFolderPreview {
  /** `~` expanded, trailing slash trimmed. */
  path: string;
  refused: SpotlightForbidden | null;
  indexed: number | null;
  /** A privacy-list entry that already covers it. */
  covered_by: string | null;
  /** Already a row on the page. */
  listed: boolean;
}

/** One reading of Spotlight's processes, summed. */
export interface SpotlightSample {
  at_ms: number;
  cpu_pct: number;
  rss_kb: number;
  cpu_secs: number;
}

export interface SpotlightWindow {
  hours: number;
  cpu_avg: number;
  cpu_peak: number;
  rss_avg_mb: number;
  rss_peak_mb: number;
  cpu_secs_per_hour: number;
  /** Hours with memory samples; the memory figures average over these (0: no memory reading). CPU may come from powerlog and cover other hours. */
  mem_hours: number;
}

/** Where the CPU figures come from: Yardmaster's samples, or macOS's energy log (powerlog) with samples filling its gaps. */
export type SpotlightCpuSource = "samples" | "powerlog";

/** One hour of Spotlight's load (the chart's raw series). */
export interface SpotlightPoint {
  /** Start of the hour, ms since the epoch. */
  at_ms: number;
  /** Hours with samples in it (0–1). */
  hours: number;
  cpu_avg: number;
  cpu_peak: number;
  rss_avg_mb: number;
  rss_peak_mb: number;
  /** Yardmaster kept at least one folder out during the hour (an "after" hour). */
  kept: boolean;
  /** The hour has memory samples (the memory fields are 0 otherwise). */
  memory: boolean;
  /** Spotlight was settling after a change of the list: drawn, counted in neither window. */
  settling: boolean;
  /** CPU seconds saved so far in the range, up to and including this hour (counted after hours only, else null); the last equals `cpu_saved_secs`. */
  saved_secs: number | null;
}

/** Files changed in one hour (the Ledger chart). */
export interface SpotlightChangeHour {
  /** Start of the hour, ms since the epoch. */
  at_ms: number;
  /** Files changed in all tool folders. */
  all: number;
  /** Files changed in folders Yardmaster keeps out. */
  kept: number;
}

export interface SpotlightImpact {
  range: ImpactRange;
  enabled_at_ms: number | null;
  /** Start of the first hour with a folder kept out since the page was turned on. */
  kept_since_ms: number | null;
  /** Logical CPUs of this Mac; CPU percents are of one core, so share = pct / cores. */
  cores: number;
  /** Both windows hold at least `min_hours`: only then are they compared. */
  comparable: boolean;
  /** Hours each window needs before a comparison is shown. */
  min_hours: number;
  /** Before anything was kept out; Yardmaster's own measuring is left out. */
  before: SpotlightWindow | null;
  /** While something was kept out (within the range). */
  after: SpotlightWindow | null;
  /** Hourly points within the range (Total: the last 90 days), oldest first. */
  series: SpotlightPoint[];
  /** The last 24 hours, oldest first (the last is the current partial hour); may be empty. */
  changes_by_hour: SpotlightChangeHour[];
  /** File changes in excluded folders Spotlight did not have to index. */
  skipped_changes: number | null;
  /** Spotlight CPU time saved since it was turned on (seconds), from the before and after rates; null until `comparable`. */
  cpu_saved_secs: number | null;
  now: SpotlightSample | null;
  cpu_source: SpotlightCpuSource;
  /** The first hour powerlog contributed, when it did. */
  history_from_ms: number | null;
  /** Before has a memory reading and after at least an hour of them. */
  memory_comparable: boolean;
  /** Spotlight settles after the latest change until then (still ahead); those hours are left out. */
  settle_until_ms: number | null;
}

/** The result of adding a folder by hand. */
export interface SpotlightAddResult {
  /** Null when it was added; else why not (nothing changed). */
  refused: SpotlightForbidden | null;
  report: SpotlightReport;
}

/* --- updates (app `updater.rs`) ------------------------------------------------------- */

/** Mirrors `updater::InstallMode`: how this copy takes a new version. */
export type InstallMode = "in_app" | "download";

/** Mirrors `updater::AvailableUpdate`: a newer release than the running one. */
export interface AvailableUpdate {
  version: string;
  /** Release date, ms since epoch, when GitHub says. */
  date_ms: number | null;
  /** The release page on GitHub. */
  release_url: string;
}

/** Mirrors `updater::UpdateStatus`. */
export interface UpdateStatus {
  /** The running version. */
  current: string;
  /** Mirrors `settings.update_check`. */
  auto_check: boolean;
  /** `in_app`: download, verify, install, restart; `download`: open the release page instead. */
  install: InstallMode;
  checking: boolean;
  installing: boolean;
  downloaded_bytes: number;
  total_bytes: number | null;
  available: AvailableUpdate | null;
  error: string | null;
  /** When the last check ended, ms since epoch. */
  checked_ms: number | null;
}
