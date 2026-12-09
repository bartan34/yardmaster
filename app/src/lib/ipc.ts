// Typed wrappers around Tauri IPC. This is the only file that talks to the Rust side.
// In `pnpm dev` inside a plain browser (no Tauri) it falls back to a fixture backend
// so the UI can be developed without launching the tray app.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  Agent,
  AppVersion,
  ActivityRequest,
  CommandsPayload,
  FilesPayload,
  PromptsPayload,
  AgentsPayload,
  AnchorPayload,
  ArchivePayload,
  VendorArchivesPayload,
  AgentDataMapPayload,
  AgentConfigPayload,
  AgentConfigRequest,
  ConfigUsage,
  SkillDetail,
  SkillRepo,
  AuditPayload,
  RisksPayload,
  RisksRequest,
  AppSettings,
  MenuBarPreview,
  MenuSlot,
  ConfigPayload,
  DashboardTab,
  DashboardTabPayload,
  Diff,
  ErrorPayload,
  ExportResult,
  HealthPayload,
  HealthRequest,
  KillReport,
  McpCopyRequest,
  McpOverview,
  McpTestResult,
  McpToolRow,
  NavigatePayload,
  Opener,
  PrunePreview,
  PruneRequest,
  ReclaimResult,
  CleanPreview,
  OwnerPreview,
  OwnerResult,
  CleanSelection,
  SpacePick,
  MakeRoom,
  SpacePayload,
  TargetDetail,
  TrashPayload,
  RuleBackupsPayload,
  RuleDocument,
  RuleEditRequest,
  RuleRestoreRequest,
  RulePathRequest,
  RowKey,
  SearchPayload,
  SessionsPayload,
  SnapshotPayload,
  Focused,
  StopSummary,
  ScanStatus,
  SecretsPayload,
  SecretsRequest,
  SkillInstallRequest,
  SkillNamesRequest,
  SkillSourceView,
  SkillUpdateRow,
  SkillLinkRequest,
  UsageLimits,
  UsagePayload,
  RelayStatus,
  ClaudeFetchStatus,
  UsageRequest,
  VendorFetchStatus,
  WritePreview,
  PermissionEdit,
  WriteResult,
  AutoCleanStatus,
  GrowthPayload,
  GrowthSpan,
} from "../types";

export const EVENTS = {
  snapshot: "ports://snapshot",
  changed: "ports://changed",
  error: "ports://error",
  config: "config://changed",
  agents: "agents://snapshot",
  limits: "limits://snapshot",
  anchor: "window://anchor",
  navigate: "window://navigate",
  dashboardTab: "dashboard://tab",
  hygieneScan: "hygiene://scan",
  reclaimChanged: "reclaim://changed",
  reclaimMeasured: "reclaim://measured",
} as const;

/** Label of the main window (`dashboard::WINDOW_LABEL`); the popover is "main". */
export const DASHBOARD_LABEL = "dashboard";

export interface PortListeners {
  onSnapshot: (payload: SnapshotPayload) => void;
  onChanged: (diff: Diff) => void;
  onError: (error: ErrorPayload) => void;
  onConfig: (config: ConfigPayload) => void;
  onAnchor: (anchor: AnchorPayload) => void;
  onNavigate: (nav: NavigatePayload) => void;
  onAgents: (agents: AgentsPayload) => void;
  onLimits: (limits: UsageLimits[]) => void;
}

interface Backend {
  getSnapshot(): Promise<SnapshotPayload>;
  /** Live agent sessions as known by the poller. */
  getAgents(): Promise<AgentsPayload>;
  /** Every tool's plan limits as the popover lists them (Claude Code and Codex always). */
  getLimits(): Promise<UsageLimits[]>;
  rescan(): Promise<void>;
  hideWindow(): Promise<void>;
  quitApp(): Promise<void>;
  /** Version and short git hash of this build, for the Settings footer. */
  appVersion(): Promise<AppVersion>;
  setPinned(pinned: boolean): Promise<void>;
  revealCwd(key: RowKey): Promise<void>;
  stopPort(key: RowKey, force: boolean): Promise<KillReport>;
  openInBrowser(url: string): Promise<void>;
  copyText(text: string): Promise<void>;
  getConfig(): Promise<ConfigPayload>;
  setLabel(key: RowKey, label: string | null): Promise<void>;
  togglePin(key: RowKey): Promise<boolean>;
  toggleHidden(key: RowKey): Promise<boolean>;
  updateSettings(settings: AppSettings): Promise<void>;
  /** The menu-bar item as Rust would draw these slots with the current numbers. */
  menuBarPreview(slots: MenuSlot[]): Promise<MenuBarPreview>;
  autostartEnabled(): Promise<boolean>;
  setAutostart(enabled: boolean): Promise<void>;
  listOpeners(): Promise<Opener[]>;
  openIn(key: RowKey, opener: string): Promise<void>;
  stopAllDev(force: boolean): Promise<KillReport[]>;
  /** Prompt describing the row, for the clipboard. */
  explainPrompt(key: RowKey): Promise<string>;
  /** Open the configured assistant or search engine in the browser. */
  explainOpen(key: RowKey, target: "assistant" | "search"): Promise<void>;
  /** Subscribe to poller events. Resolves to a function that removes every listener. */
  subscribe(handlers: PortListeners): Promise<UnlistenFn>;
  /** Label of the window this WebView runs in. */
  windowLabel(): string;
  /** Open or focus the main window, optionally on a tab. */
  openDashboard(tab?: DashboardTab): Promise<void>;
  /** The tab (and Reclaim page) the main window was opened on, once. */
  takeDashboardTab(): Promise<DashboardTabPayload | null>;
  /** Switch requests for an already open main window. */
  onDashboardTab(handler: (request: DashboardTabPayload) => void): Promise<UnlistenFn>;
  /** Read-only scan of every agent's session files. */
  listSessions(): Promise<SessionsPayload>;
  /** Full-text search of prompts and replies in the last listed sessions. */
  searchSessions(query: string): Promise<SearchPayload>;
  /** Tokens used in a period, from the last listed sessions. */
  getUsage(request: UsageRequest): Promise<UsagePayload>;
  /** The statusLine relay line for Claude Code's limits and whether a reading arrived. */
  limitsRelay(): Promise<RelayStatus>;
  /** How Claude Code's limits are fetched: source, attempts, what is available on this Mac. */
  claudeLimitsStatus(): Promise<ClaudeFetchStatus>;
  /** Fetch Claude Code's limits now; the result arrives through the limits event. */
  refreshClaudeLimits(): Promise<void>;
  /** Save (or with null remove) the claude.ai session key. Rejects with a message on a bad key; never returns the key. */
  setClaudeSessionKey(key: string | null): Promise<void>;
  /** What the Cursor and Codex reset-credits fetches last did and can use. */
  vendorLimitsStatus(): Promise<VendorFetchStatus>;
  /** Ask cursor.com, Gemini, and chatgpt.com now (whichever Settings turn on), or only `agent`'s vendor (a card's own Refresh: `cursor`, `gemini-cli`, `codex`); results arrive through the limits event. */
  refreshVendorLimits(agent?: string): Promise<void>;
  /** Save (or with null remove) a cursor.com session cookie. Rejects with a message on a bad cookie; never returns it. */
  setCursorCookie(cookie: string | null): Promise<void>;
  setGeminiCookie(cookie: string | null): Promise<void>;
  /** Dry run of setting up (or with `undo`, removing) the relay in Claude Code's status line; nothing changes until `applyWrite`. */
  planStatusline(undo: boolean): Promise<WritePreview>;
  /** Dry run of one permission change in a settings file the inventory found; nothing changes until `applyWrite`. */
  planPermissionEdit(request: PermissionEdit): Promise<WritePreview>;
  /** What each agent loads from disk: MCP servers, skills, rules, hooks, permissions. */
  getAgentConfig(request: AgentConfigRequest): Promise<AgentConfigPayload>;
  /** MCP server and skill use counted from the last 30 days of transcripts; slow, so on request. */
  getConfigUsage(): Promise<ConfigUsage>;
  getSkillDetail(request: { name: string }): Promise<SkillDetail>;
  searchSkillRepos(query: string): Promise<SkillRepo[]>;
  /** Scan every transcript and config file for credentials (read-only; previews are masked). */
  scanSecrets(request: SecretsRequest): Promise<SecretsPayload>;
  /** The stored scan record: last scheduled scan and the schedule. */
  hygieneScanStatus(): Promise<ScanStatus>;
  /** A scheduled scan started or finished. */
  onHygieneScan(handler: (status: ScanStatus) => void): Promise<UnlistenFn>;
  /** What one session did, from its tool calls (`agent:id` key from History). */
  auditSession(key: string): Promise<AuditPayload>;
  /** Risky actions across every session in a window (cheap: the backend caches per session). */
  listRisks(request: RisksRequest): Promise<RisksPayload>;
  /** Save one session as Markdown in Downloads (never overwrites) and reveal it. */
  exportSession(key: string, redact: boolean): Promise<ExportResult>;
  /** What the user typed into agents, newest first, secrets masked. */
  listPrompts(request: ActivityRequest): Promise<PromptsPayload>;
  /** Shell commands agents ran, newest first, with risk flags; secrets masked. */
  listCommands(request: ActivityRequest): Promise<CommandsPayload>;
  /** Files agents wrote or edited, per project. */
  listFiles(request: ActivityRequest): Promise<FilesPayload>;
  /** End a live agent session and everything it started. */
  endAgentSession(key: string, force: boolean): Promise<StopSummary>;
  /** Bring the terminal hosting a live session to the front. */
  focusSession(key: string): Promise<Focused>;
  /** Stop the given leftovers, or every sweepable one when `keys` is null. */
  stopLeftovers(keys: string[] | null, force: boolean): Promise<StopSummary>;
  /** Reclaim dry run; nothing moves until `runPrune` with its `plan_id`. */
  previewPrune(request: PruneRequest): Promise<PrunePreview>;
  /** Move the previewed sessions into the archive. */
  runPrune(planId: number): Promise<ReclaimResult>;
  /** Archived batches, newest first. */
  getArchive(): Promise<ArchivePayload>;
  /** Chats the agents archived themselves (read-only). */
  vendorArchives(): Promise<VendorArchivesPayload>;
  /** What each agent keeps on disk, by category; `rescan` measures again instead of using the last result. */
  agentDataMap(rescan: boolean): Promise<AgentDataMapPayload>;
  /** Move a batch back where it came from (never overwrites). */
  restoreArchive(id: string): Promise<ReclaimResult>;
  /** Delete batches for good: the given ones, or all when `ids` is null. */
  emptyArchive(ids: string[] | null): Promise<ReclaimResult>;
  /** Reclaim overview of dev data on disk; `rescan` measures again instead of using the last scan. */
  spaceOverview(rescan: boolean): Promise<SpacePayload>;
  /** One target with its items. */
  spaceTarget(id: string): Promise<TargetDetail>;
  /**
   * Dry run; nothing moves until `runClean` with its `plan_id`. `confirmed` are items the
   * user chose to move after the warning that they are in use.
   */
  previewClean(selection: CleanSelection, confirmed?: SpacePick[]): Promise<CleanPreview>;
  /** Move the previewed items to the system Trash; the result says what free space really did. */
  runClean(planId: number): Promise<ReclaimResult>;
  /** Plan how to reach `goalBytes` free, safest items first; `unticked` picks stay listed but leave the totals. Moves nothing. */
  spaceMakeRoom(goalBytes: number, unticked: { target: string; path: string }[]): Promise<MakeRoom>;
  spaceSizeLabel(bytes: number): Promise<string>;
  /** Dry run of an owner's cleanup command for a target; nothing runs until `runOwnerCommand`. */
  previewOwnerCommand(target: string): Promise<OwnerPreview>;
  /** Run the previewed owner command (checked again first). */
  runOwnerCommand(planId: number): Promise<OwnerResult>;
  /** Dev-data size history for the Growth chart. */
  spaceGrowth(span: GrowthSpan): Promise<GrowthPayload>;
  /** Auto clean: last and next run, and the safe targets with their ticks. */
  autoCleanStatus(): Promise<AutoCleanStatus>;
  /** Auto clean stops skipping a target the user put back from the Trash ("Include again"). */
  autoCleanInclude(id: string): Promise<void>;
  /** Check a folder for project build output; resolves to the cleaned absolute path, rejects with a message. */
  checkReclaimRoot(path: string): Promise<string>;
  /** Something moved dev data without the UI asking (an auto clean); reload. */
  onReclaimChanged(handler: () => void): Promise<UnlistenFn>;
  /** A dev-data scan ended (the background one included); the cached overview is fresh, reload. */
  onReclaimMeasured(handler: () => void): Promise<UnlistenFn>;
  /** What Yardmaster moved to the Trash, newest first. */
  trashList(): Promise<TrashPayload>;
  /** Put a batch back, or one item of it (`item` is its index). */
  restoreTrash(batch: string, item: number | null): Promise<ReclaimResult>;
  /** The quiet line about the last auto clean (`Auto clean moved 1.1 GB on Monday`), only when it moved something in the last 7 days. */
  popoverDiskNote(): Promise<string | null>;
  /** Open the main window on Reclaim, on this target's page (the overview when unknown). */
  openReclaimTarget(target: string | null): Promise<void>;
  /** Show the Trash in the file manager. Yardmaster never empties it. */
  revealTrash(): Promise<void>;
  /** Yardmaster's own MCP server: the command, each installed agent's state, and its tools. */
  getMcpOverview(): Promise<McpOverview>;
  /** Dry run of adding Yardmaster's server to agents (every one without it when empty); nothing changes until `applyWrite`. */
  planMcpConnect(to: Agent[]): Promise<WritePreview>;
  /** Dry run of removing Yardmaster's server from agents (every one that has it when empty). */
  planMcpDisconnect(to: Agent[]): Promise<WritePreview>;
  /** Turn one tool on or off in the config file; resolves with the new tool list. */
  setMcpToolEnabled(tool: string, enabled: boolean): Promise<McpToolRow[]>;
  /** Start the server once, ask for its tools, stop it. */
  testMcpServer(): Promise<McpTestResult>;
  /** Dry run of copying an MCP server to other agents; nothing changes until `applyWrite`. */
  planMcpCopy(request: McpCopyRequest): Promise<WritePreview>;
  /** Dry run of linking skills into agents, or removing those links. */
  planSkillLinks(request: SkillLinkRequest): Promise<WritePreview>;
  /** Start each MCP server group once, ask for its tools, stop it (up to 10 s each). */
  checkMcpServers(request: HealthRequest): Promise<HealthPayload>;
  /** Dry run of installing a skill from GitHub (clones into a scratch folder; nothing runs). */
  planSkillInstall(request: SkillInstallRequest): Promise<WritePreview>;
  /** Installed skills whose GitHub source was recorded; read from disk, no network. */
  skillSources(): Promise<SkillSourceView[]>;
  /** Ask GitHub whether those skills have a newer version; runs only on a click. */
  checkSkillUpdates(request: SkillNamesRequest): Promise<SkillUpdateRow[]>;
  /** Dry run of updating one skill (`spec` is its folder name). */
  planSkillUpdate(request: SkillInstallRequest): Promise<WritePreview>;
  /** Dry run of updating several skills (every skill with a recorded source when `names` is empty). */
  planSkillUpdates(request: SkillNamesRequest): Promise<WritePreview>;
  /** The text of an editable rule file, for the editor to start from. */
  readRuleFile(request: RulePathRequest): Promise<RuleDocument>;
  /** Dry run of replacing a rule file's text: a line diff. */
  planRuleEdit(request: RuleEditRequest): Promise<WritePreview>;
  /** Dry run of making a drifted CLAUDE.md or GEMINI.md import the AGENTS.md next to it. */
  planDriftFix(request: RulePathRequest): Promise<WritePreview>;
  /** The backups Yardmaster took of a rule file, newest first, each diffed against it now. */
  listRuleBackups(request: RulePathRequest): Promise<RuleBackupsPayload>;
  /** Dry run of restoring a backup: an ordinary rule edit with the backup's text. */
  planRuleRestore(request: RuleRestoreRequest): Promise<WritePreview>;
  /** Apply the previewed change; runs each agent's own command, which can take a while. */
  applyWrite(planId: number): Promise<WriteResult>;
}

const tauriBackend: Backend = {
  getSnapshot: () => invoke<SnapshotPayload>("get_snapshot"),
  getAgents: () => invoke<AgentsPayload>("get_agents"),
  getLimits: () => invoke<UsageLimits[]>("get_limits"),
  rescan: () => invoke("rescan"),
  hideWindow: () => invoke("hide_window"),
  quitApp: () => invoke("quit_app"),
  appVersion: () => invoke<AppVersion>("app_version"),
  setPinned: (pinned) => invoke("set_pinned", { pinned }),
  revealCwd: (key) => invoke("reveal_cwd", { key }),
  stopPort: (key, force) => invoke<KillReport>("stop_port", { key, force }),
  openInBrowser: (url) => openUrl(url),
  copyText: (text) => writeText(text),
  getConfig: () => invoke<ConfigPayload>("get_config"),
  setLabel: (key, label) => invoke("set_label", { key, label }),
  togglePin: (key) => invoke<boolean>("toggle_pin", { key }),
  toggleHidden: (key) => invoke<boolean>("toggle_hidden", { key }),
  updateSettings: (settings) => invoke("update_settings", { settings }),
  menuBarPreview: (slots) => invoke<MenuBarPreview>("menu_bar_preview", { slots }),
  autostartEnabled: () => invoke<boolean>("autostart_enabled"),
  setAutostart: (enabled) => invoke("set_autostart", { enabled }),
  listOpeners: () => invoke<Opener[]>("list_openers"),
  openIn: (key, opener) => invoke("open_in", { key, opener }),
  stopAllDev: (force) => invoke<KillReport[]>("stop_all_dev", { force }),
  explainPrompt: (key) => invoke<string>("explain_prompt", { key }),
  explainOpen: (key, target) => invoke("explain_open", { key, target }),
  async subscribe(handlers) {
    const unlisteners = await Promise.all([
      listen<SnapshotPayload>(EVENTS.snapshot, (e) => handlers.onSnapshot(e.payload)),
      listen<Diff>(EVENTS.changed, (e) => handlers.onChanged(e.payload)),
      listen<ErrorPayload>(EVENTS.error, (e) => handlers.onError(e.payload)),
      listen<ConfigPayload>(EVENTS.config, (e) => handlers.onConfig(e.payload)),
      listen<AnchorPayload>(EVENTS.anchor, (e) => handlers.onAnchor(e.payload)),
      listen<NavigatePayload>(EVENTS.navigate, (e) => handlers.onNavigate(e.payload)),
      listen<AgentsPayload>(EVENTS.agents, (e) => handlers.onAgents(e.payload)),
      listen<UsageLimits[]>(EVENTS.limits, (e) => handlers.onLimits(e.payload)),
    ]);
    return () => {
      for (const un of unlisteners) un();
    };
  },
  windowLabel: () => getCurrentWebviewWindow().label,
  openDashboard: (tab) => invoke("open_dashboard", { tab: tab ?? null }),
  takeDashboardTab: () => invoke<DashboardTabPayload | null>("take_dashboard_tab"),
  onDashboardTab: (handler) => listen<DashboardTabPayload>(EVENTS.dashboardTab, (e) => handler(e.payload)),
  listSessions: () => invoke<SessionsPayload>("list_sessions"),
  searchSessions: (query) => invoke<SearchPayload>("search_sessions", { query }),
  exportSession: (key, redact) => invoke<ExportResult>("export_session", { key, redact }),
  listPrompts: (request) => invoke<PromptsPayload>("list_prompts", { request }),
  listCommands: (request) => invoke<CommandsPayload>("list_commands", { request }),
  listFiles: (request) => invoke<FilesPayload>("list_files", { request }),
  getUsage: (request) => invoke<UsagePayload>("get_usage", { request }),
  limitsRelay: () => invoke<RelayStatus>("limits_relay"),
  claudeLimitsStatus: () => invoke<ClaudeFetchStatus>("claude_limits_status"),
  refreshClaudeLimits: () => invoke<void>("refresh_claude_limits"),
  setClaudeSessionKey: (key) => invoke<void>("set_claude_session_key", { key }),
  vendorLimitsStatus: () => invoke<VendorFetchStatus>("vendor_limits_status"),
  refreshVendorLimits: (agent) => invoke<void>("refresh_vendor_limits", { agent: agent ?? null }),
  setCursorCookie: (cookie) => invoke<void>("set_cursor_cookie", { cookie }),
  setGeminiCookie: (cookie) => invoke<void>("set_gemini_cookie", { cookie }),
  planStatusline: (undo) => invoke<WritePreview>("plan_statusline", { undo }),
  planPermissionEdit: (request) => invoke<WritePreview>("plan_permission_edit", { request }),
  getAgentConfig: (request) => invoke<AgentConfigPayload>("get_agent_config", { request }),
  getConfigUsage: () => invoke<ConfigUsage>("get_config_usage"),
  getSkillDetail: (request) => invoke<SkillDetail>("get_skill_detail", { request }),
  searchSkillRepos: (query) => invoke<SkillRepo[]>("search_skill_repos", { query }),
  scanSecrets: (request) => invoke<SecretsPayload>("scan_secrets", { request }),
  hygieneScanStatus: () => invoke<ScanStatus>("hygiene_scan_status"),
  onHygieneScan: (handler) => listen<ScanStatus>(EVENTS.hygieneScan, (e) => handler(e.payload)),
  auditSession: (key) => invoke<AuditPayload>("audit_session", { key }),
  listRisks: (request) => invoke<RisksPayload>("list_risks", { request }),
  endAgentSession: (key, force) => invoke<StopSummary>("end_agent_session", { key, force }),
  focusSession: (key) => invoke<Focused>("focus_session", { key }),
  stopLeftovers: (keys, force) => invoke<StopSummary>("stop_leftovers", { keys, force }),
  previewPrune: (request) => invoke<PrunePreview>("preview_prune", { request }),
  runPrune: (planId) => invoke<ReclaimResult>("run_prune", { planId }),
  getArchive: () => invoke<ArchivePayload>("get_archive"),
  vendorArchives: () => invoke<VendorArchivesPayload>("vendor_archives"),
  agentDataMap: (rescan) => invoke<AgentDataMapPayload>("agent_data_map", { rescan }),
  restoreArchive: (id) => invoke<ReclaimResult>("restore_archive", { id }),
  emptyArchive: (ids) => invoke<ReclaimResult>("empty_archive", { ids }),
  spaceOverview: (rescan) => invoke<SpacePayload>("space_overview", { rescan }),
  spaceTarget: (id) => invoke<TargetDetail>("space_target", { id }),
  previewClean: (selection, confirmed = []) => invoke<CleanPreview>("preview_clean", { selection, confirmed }),
  runClean: (planId) => invoke<ReclaimResult>("run_clean", { planId }),
  spaceMakeRoom: (goalBytes, unticked) => invoke<MakeRoom>("space_make_room", { goalBytes, unticked }),
  spaceSizeLabel: (bytes) => invoke<string>("space_size_label", { bytes }),
  previewOwnerCommand: (target) => invoke<OwnerPreview>("preview_owner_command", { target }),
  runOwnerCommand: (planId) => invoke<OwnerResult>("run_owner_command", { planId }),
  spaceGrowth: (span) => invoke<GrowthPayload>("space_growth", { span }),
  autoCleanStatus: () => invoke<AutoCleanStatus>("auto_clean_status"),
  autoCleanInclude: (id) => invoke<void>("auto_clean_include", { id }),
  checkReclaimRoot: (path) => invoke<string>("check_reclaim_root", { path }),
  onReclaimChanged: (handler) => listen<null>(EVENTS.reclaimChanged, () => handler()),
  onReclaimMeasured: (handler) => listen<null>(EVENTS.reclaimMeasured, () => handler()),
  trashList: () => invoke<TrashPayload>("trash_list"),
  restoreTrash: (batch, item) => invoke<ReclaimResult>("restore_trash", { batch, item }),
  popoverDiskNote: () => invoke<string | null>("popover_disk_note"),
  openReclaimTarget: (target) => invoke<void>("open_reclaim_target", { target }),
  revealTrash: () => invoke<void>("reveal_trash"),
  getMcpOverview: () => invoke<McpOverview>("get_mcp_overview"),
  planMcpConnect: (to) => invoke<WritePreview>("plan_mcp_connect", { to }),
  planMcpDisconnect: (to) => invoke<WritePreview>("plan_mcp_disconnect", { to }),
  setMcpToolEnabled: (tool, enabled) => invoke<McpToolRow[]>("set_mcp_tool_enabled", { tool, enabled }),
  testMcpServer: () => invoke<McpTestResult>("test_mcp_server"),
  planMcpCopy: (request) => invoke<WritePreview>("plan_mcp_copy", { request }),
  planSkillLinks: (request) => invoke<WritePreview>("plan_skill_links", { request }),
  checkMcpServers: (request) => invoke<HealthPayload>("check_mcp_servers", { request }),
  planSkillInstall: (request) => invoke<WritePreview>("plan_skill_install", { request }),
  skillSources: () => invoke<SkillSourceView[]>("skill_sources"),
  checkSkillUpdates: (request) => invoke<SkillUpdateRow[]>("check_skill_updates", { request }),
  planSkillUpdate: (request) => invoke<WritePreview>("plan_skill_update", { request }),
  planSkillUpdates: (request) => invoke<WritePreview>("plan_skill_updates", { request }),
  readRuleFile: (request) => invoke<RuleDocument>("read_rule_file", { request }),
  planRuleEdit: (request) => invoke<WritePreview>("plan_rule_edit", { request }),
  planDriftFix: (request) => invoke<WritePreview>("plan_drift_fix", { request }),
  listRuleBackups: (request) => invoke<RuleBackupsPayload>("list_rule_backups", { request }),
  planRuleRestore: (request) => invoke<WritePreview>("plan_rule_restore", { request }),
  applyWrite: (planId) => invoke<WriteResult>("apply_write", { planId }),
};

const hasTauri = "__TAURI_INTERNALS__" in window;

const backend: Backend =
  !hasTauri && import.meta.env.DEV ? (await import("./mock")).mockBackend : tauriBackend;

export const {
  getSnapshot,
  getAgents,
  getLimits,
  rescan,
  hideWindow,
  quitApp,
  appVersion,
  setPinned,
  revealCwd,
  stopPort,
  openInBrowser,
  copyText,
  getConfig,
  setLabel,
  togglePin,
  toggleHidden,
  updateSettings,
  menuBarPreview,
  autostartEnabled,
  setAutostart,
  listOpeners,
  openIn,
  stopAllDev,
  explainPrompt,
  explainOpen,
  subscribe,
  windowLabel,
  openDashboard,
  takeDashboardTab,
  onDashboardTab,
  listSessions,
  searchSessions,
  exportSession,
  listPrompts,
  listCommands,
  listFiles,
  getUsage,
  limitsRelay,
  claudeLimitsStatus,
  refreshClaudeLimits,
  setClaudeSessionKey,
  vendorLimitsStatus,
  refreshVendorLimits,
  setCursorCookie,
  setGeminiCookie,
  planStatusline,
  planPermissionEdit,
  getAgentConfig,
  getConfigUsage,
  getSkillDetail,
  searchSkillRepos,
  scanSecrets,
  hygieneScanStatus,
  onHygieneScan,
  auditSession,
  listRisks,
  endAgentSession,
  focusSession,
  stopLeftovers,
  previewPrune,
  runPrune,
  getArchive,
  vendorArchives,
  agentDataMap,
  restoreArchive,
  emptyArchive,
  spaceOverview,
  spaceTarget,
  previewClean,
  runClean,
  spaceMakeRoom,
  spaceSizeLabel,
  previewOwnerCommand,
  runOwnerCommand,
  spaceGrowth,
  autoCleanStatus,
  autoCleanInclude,
  checkReclaimRoot,
  onReclaimChanged,
  onReclaimMeasured,
  trashList,
  restoreTrash,
  popoverDiskNote,
  openReclaimTarget,
  revealTrash,
  getMcpOverview,
  planMcpConnect,
  planMcpDisconnect,
  setMcpToolEnabled,
  testMcpServer,
  planMcpCopy,
  planSkillLinks,
  checkMcpServers,
  planSkillInstall,
  skillSources,
  checkSkillUpdates,
  planSkillUpdate,
  planSkillUpdates,
  readRuleFile,
  planRuleEdit,
  planDriftFix,
  listRuleBackups,
  planRuleRestore,
  applyWrite,
} = backend;
