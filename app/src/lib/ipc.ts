// Typed wrappers around Tauri IPC. This is the only file that talks to the Rust side.
// In `pnpm dev` inside a plain browser (no Tauri) it falls back to a fixture backend
// so the UI can be developed without launching the tray app.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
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
  UsagePage,
  NowUsage,
  UsagePageRequest,
  UsagePayload,
  PricePageRequest,
  PriceStatus,
  UpdateStatus,
  PriceView,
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
  ImpactRange,
  SpotlightAddResult,
  SpotlightApplyReport,
  SpotlightFolderPreview,
  SpotlightImpact,
  SpotlightPlan,
  SpotlightReport,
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
  spotlightChanged: "spotlight://changed",
  pricesChanged: "prices://changed",
  updatesChanged: "updates://changed",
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

/** A drag over the window: hovering, gone, or dropped with these paths. */
export interface WindowDrop {
  kind: "over" | "leave" | "drop";
  paths: string[];
}

const tauriBackend = {
  getSnapshot: (): Promise<SnapshotPayload> => invoke<SnapshotPayload>("get_snapshot"),
  /** Live agent sessions as known by the poller. */
  getAgents: (): Promise<AgentsPayload> => invoke<AgentsPayload>("get_agents"),
  /** Every tool's plan limits as the popover lists them (Claude Code and Codex always). */
  getLimits: (): Promise<UsageLimits[]> => invoke<UsageLimits[]>("get_limits"),
  rescan: (): Promise<void> => invoke<void>("rescan"),
  hideWindow: (): Promise<void> => invoke<void>("hide_window"),
  quitApp: (): Promise<void> => invoke<void>("quit_app"),
  /** Version and short git hash of this build, for the Settings footer. */
  appVersion: (): Promise<AppVersion> => invoke<AppVersion>("app_version"),
  setPinned: (pinned: boolean): Promise<void> => invoke<void>("set_pinned", { pinned }),
  revealCwd: (key: RowKey): Promise<void> => invoke<void>("reveal_cwd", { key }),
  stopPort: (key: RowKey, force: boolean): Promise<KillReport> => invoke<KillReport>("stop_port", { key, force }),
  openInBrowser: (url: string): Promise<void> => openUrl(url),
  copyText: (text: string): Promise<void> => writeText(text),
  getConfig: (): Promise<ConfigPayload> => invoke<ConfigPayload>("get_config"),
  setLabel: (key: RowKey, label: string | null): Promise<void> => invoke<void>("set_label", { key, label }),
  togglePin: (key: RowKey): Promise<boolean> => invoke<boolean>("toggle_pin", { key }),
  toggleHidden: (key: RowKey): Promise<boolean> => invoke<boolean>("toggle_hidden", { key }),
  updateSettings: (settings: AppSettings): Promise<void> => invoke<void>("update_settings", { settings }),
  /** The menu-bar item as Rust would draw these slots with the current numbers. */
  menuBarPreview: (slots: MenuSlot[]): Promise<MenuBarPreview> => invoke<MenuBarPreview>("menu_bar_preview", { slots }),
  autostartEnabled: (): Promise<boolean> => invoke<boolean>("autostart_enabled"),
  setAutostart: (enabled: boolean): Promise<void> => invoke<void>("set_autostart", { enabled }),
  listOpeners: (): Promise<Opener[]> => invoke<Opener[]>("list_openers"),
  openIn: (key: RowKey, opener: string): Promise<void> => invoke<void>("open_in", { key, opener }),
  stopAllDev: (force: boolean): Promise<KillReport[]> => invoke<KillReport[]>("stop_all_dev", { force }),
  /** Prompt describing the row, for the clipboard. */
  explainPrompt: (key: RowKey): Promise<string> => invoke<string>("explain_prompt", { key }),
  /** Open the configured assistant or search engine in the browser. */
  explainOpen: (key: RowKey, target: "assistant" | "search"): Promise<void> => invoke<void>("explain_open", { key, target }),
  /** Subscribe to poller events. Resolves to a function that removes every listener. */
  async subscribe(handlers: PortListeners): Promise<UnlistenFn> {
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
  /** Label of the window this WebView runs in. */
  windowLabel: (): string => getCurrentWebviewWindow().label,
  /** Open or focus the main window, optionally on a tab. */
  openDashboard: (tab?: DashboardTab): Promise<void> => invoke<void>("open_dashboard", { tab: tab ?? null }),
  /** The tab (and Reclaim page) the main window was opened on, once. */
  takeDashboardTab: (): Promise<DashboardTabPayload | null> => invoke<DashboardTabPayload | null>("take_dashboard_tab"),
  /** Switch requests for an already open main window. */
  onDashboardTab: (handler: (request: DashboardTabPayload) => void): Promise<UnlistenFn> =>
    listen<DashboardTabPayload>(EVENTS.dashboardTab, (e) => handler(e.payload)),
  /** Read-only scan of every agent's session files. */
  listSessions: (): Promise<SessionsPayload> => invoke<SessionsPayload>("list_sessions"),
  /** Full-text search of prompts and replies in the last listed sessions. */
  searchSessions: (query: string): Promise<SearchPayload> => invoke<SearchPayload>("search_sessions", { query }),
  /** Save one session as Markdown in Downloads (never overwrites) and reveal it. */
  exportSession: (key: string, redact: boolean): Promise<ExportResult> => invoke<ExportResult>("export_session", { key, redact }),
  /** What the user typed into agents, newest first, secrets masked. */
  listPrompts: (request: ActivityRequest): Promise<PromptsPayload> => invoke<PromptsPayload>("list_prompts", { request }),
  /** Shell commands agents ran, newest first, with risk flags; secrets masked. */
  listCommands: (request: ActivityRequest): Promise<CommandsPayload> => invoke<CommandsPayload>("list_commands", { request }),
  /** Files agents wrote or edited, per project. */
  listFiles: (request: ActivityRequest): Promise<FilesPayload> => invoke<FilesPayload>("list_files", { request }),
  /** Tokens used in a period, from the last listed sessions. */
  getUsage: (request: UsageRequest): Promise<UsagePayload> => invoke<UsagePayload>("get_usage", { request }),
  /** The main window's Usage page for one range and Count preset. */
  getUsagePage: (request: UsagePageRequest): Promise<UsagePage> => invoke<UsagePage>("get_usage_page", { request }),
  /** Today's tokens by hour, in total and per agent, with yesterday's total (Now's "Usage & limits"). */
  getNowUsage: (): Promise<NowUsage> => invoke<NowUsage>("get_now_usage"),
  /** Prices' setting, the stored rate table, and the last download. */
  priceStatus: (): Promise<PriceStatus> => invoke<PriceStatus>("price_status"),
  /** Turn prices on (downloads the rate table at once) or off. */
  setPricesEnabled: (enabled: boolean): Promise<PriceStatus> => invoke<PriceStatus>("set_prices_enabled", { enabled }),
  /** "Update prices": download the rate table now (nothing while prices are off). */
  refreshPrices: (): Promise<PriceStatus> => invoke<PriceStatus>("refresh_prices"),
  /** The Prices page: estimated cost over 7, 30, or 90 days, computed now and never stored. */
  getPriceView: (request: PricePageRequest): Promise<PriceView> => invoke<PriceView>("get_price_view", { request }),
  /** A price download started or ended, or prices were turned on or off. */
  onPricesChanged: (handler: () => void): Promise<UnlistenFn> => listen<null>(EVENTS.pricesChanged, () => handler()),
  /** The running version, the setting, and whether a newer release is known. */
  updateStatus: (): Promise<UpdateStatus> => invoke<UpdateStatus>("update_status"),
  /** Ask GitHub for a newer release now (up to 30 s). */
  checkForUpdate: (): Promise<UpdateStatus> => invoke<UpdateStatus>("check_for_update"),
  /** Download, verify, and install the update, then restart; rejects with a message (may never resolve on success). */
  installUpdate: (): Promise<void> => invoke<void>("install_update"),
  /** Open a release's page on GitHub in the browser (null: the newest). */
  openReleasePage: (version: string | null): Promise<void> => invoke<void>("open_release_page", { version }),
  /** A check or install started, progressed, or ended. */
  onUpdatesChanged: (handler: () => void): Promise<UnlistenFn> => listen<null>(EVENTS.updatesChanged, () => handler()),
  /** The statusLine relay line for Claude Code's limits and whether a reading arrived. */
  limitsRelay: (): Promise<RelayStatus> => invoke<RelayStatus>("limits_relay"),
  /** How Claude Code's limits are fetched: source, attempts, what is available on this Mac. */
  claudeLimitsStatus: (): Promise<ClaudeFetchStatus> => invoke<ClaudeFetchStatus>("claude_limits_status"),
  /** Fetch Claude Code's limits now; the result arrives through the limits event. */
  refreshClaudeLimits: (): Promise<void> => invoke<void>("refresh_claude_limits"),
  /** Save (or with null remove) the claude.ai session key. Rejects with a message on a bad key; never returns the key. */
  setClaudeSessionKey: (key: string | null): Promise<void> => invoke<void>("set_claude_session_key", { key }),
  /** What the Cursor and Codex reset-credits fetches last did and can use. */
  vendorLimitsStatus: (): Promise<VendorFetchStatus> => invoke<VendorFetchStatus>("vendor_limits_status"),
  /** Ask cursor.com, Gemini, and chatgpt.com now (whichever Settings turn on), or only `agent`'s vendor. */
  refreshVendorLimits: (agent?: string): Promise<void> => invoke<void>("refresh_vendor_limits", { agent: agent ?? null }),
  /** Save (or with null remove) a cursor.com session cookie. */
  setCursorCookie: (cookie: string | null): Promise<void> => invoke<void>("set_cursor_cookie", { cookie }),
  setGeminiCookie: (cookie: string | null): Promise<void> => invoke<void>("set_gemini_cookie", { cookie }),
  /** Dry run of setting up (or with `undo`, removing) the relay in Claude Code's status line. */
  planStatusline: (undo: boolean): Promise<WritePreview> => invoke<WritePreview>("plan_statusline", { undo }),
  /** Dry run of one permission change in a settings file the inventory found. */
  planPermissionEdit: (request: PermissionEdit): Promise<WritePreview> => invoke<WritePreview>("plan_permission_edit", { request }),
  /** What each agent loads from disk: MCP servers, skills, rules, hooks, permissions. */
  getAgentConfig: (request: AgentConfigRequest): Promise<AgentConfigPayload> => invoke<AgentConfigPayload>("get_agent_config", { request }),
  /** MCP server and skill use counted from the last 30 days of transcripts; slow, so on request. */
  getConfigUsage: (): Promise<ConfigUsage> => invoke<ConfigUsage>("get_config_usage"),
  getSkillDetail: (request: { name: string }): Promise<SkillDetail> => invoke<SkillDetail>("get_skill_detail", { request }),
  searchSkillRepos: (query: string): Promise<SkillRepo[]> => invoke<SkillRepo[]>("search_skill_repos", { query }),
  /** Scan every transcript and config file for credentials (read-only; previews are masked). */
  scanSecrets: (request: SecretsRequest): Promise<SecretsPayload> => invoke<SecretsPayload>("scan_secrets", { request }),
  /** The stored scan record: last scheduled scan and the schedule. */
  hygieneScanStatus: (): Promise<ScanStatus> => invoke<ScanStatus>("hygiene_scan_status"),
  /** A scheduled scan started or finished. */
  onHygieneScan: (handler: (status: ScanStatus) => void): Promise<UnlistenFn> =>
    listen<ScanStatus>(EVENTS.hygieneScan, (e) => handler(e.payload)),
  /** What one session did, from its tool calls (`agent:id` key from History). */
  auditSession: (key: string): Promise<AuditPayload> => invoke<AuditPayload>("audit_session", { key }),
  /** Risky actions across every session in a window. */
  listRisks: (request: RisksRequest): Promise<RisksPayload> => invoke<RisksPayload>("list_risks", { request }),
  /** End a live agent session and everything it started. */
  endAgentSession: (key: string, force: boolean): Promise<StopSummary> => invoke<StopSummary>("end_agent_session", { key, force }),
  /** Bring the terminal hosting a live session to the front. */
  focusSession: (key: string): Promise<Focused> => invoke<Focused>("focus_session", { key }),
  /** Stop the given leftovers, or every sweepable one when `keys` is null. */
  stopLeftovers: (keys: string[] | null, force: boolean): Promise<StopSummary> => invoke<StopSummary>("stop_leftovers", { keys, force }),
  /** Reclaim dry run; nothing moves until `runPrune` with its `plan_id`. */
  previewPrune: (request: PruneRequest): Promise<PrunePreview> => invoke<PrunePreview>("preview_prune", { request }),
  /** Move the previewed sessions into the archive. */
  runPrune: (planId: number): Promise<ReclaimResult> => invoke<ReclaimResult>("run_prune", { planId }),
  /** Archived batches, newest first. */
  getArchive: (): Promise<ArchivePayload> => invoke<ArchivePayload>("get_archive"),
  /** Chats the agents archived themselves (read-only). */
  vendorArchives: (): Promise<VendorArchivesPayload> => invoke<VendorArchivesPayload>("vendor_archives"),
  /** What each agent keeps on disk, by category. */
  agentDataMap: (rescan: boolean): Promise<AgentDataMapPayload> => invoke<AgentDataMapPayload>("agent_data_map", { rescan }),
  /** Move a batch back where it came from (never overwrites). */
  restoreArchive: (id: string): Promise<ReclaimResult> => invoke<ReclaimResult>("restore_archive", { id }),
  /** Delete batches for good: the given ones, or all when `ids` is null. */
  emptyArchive: (ids: string[] | null): Promise<ReclaimResult> => invoke<ReclaimResult>("empty_archive", { ids }),
  /** Reclaim overview of dev data on disk; `rescan` measures again instead of using the last scan. */
  spaceOverview: (rescan: boolean): Promise<SpacePayload> => invoke<SpacePayload>("space_overview", { rescan }),
  /** One target with its items. */
  spaceTarget: (id: string): Promise<TargetDetail> => invoke<TargetDetail>("space_target", { id }),
  /**
   * Dry run; nothing moves until `runClean` with its `plan_id`. `confirmed` are items the
   * user chose to move after the warning that they are in use.
   */
  previewClean: (selection: CleanSelection, confirmed: SpacePick[] = []): Promise<CleanPreview> =>
    invoke<CleanPreview>("preview_clean", { selection, confirmed }),
  /** Move the previewed items to the system Trash. */
  runClean: (planId: number): Promise<ReclaimResult> => invoke<ReclaimResult>("run_clean", { planId }),
  /** Plan how to reach `goalBytes` free, safest items first. */
  spaceMakeRoom: (goalBytes: number, unticked: { target: string; path: string }[]): Promise<MakeRoom> =>
    invoke<MakeRoom>("space_make_room", { goalBytes, unticked }),
  spaceSizeLabel: (bytes: number): Promise<string> => invoke<string>("space_size_label", { bytes }),
  /** Dry run of an owner's cleanup command for a target. */
  previewOwnerCommand: (target: string): Promise<OwnerPreview> => invoke<OwnerPreview>("preview_owner_command", { target }),
  /** Run the previewed owner command (checked again first); `chosen` names the ticked runtimes. */
  runOwnerCommand: (planId: number, chosen?: string[]): Promise<OwnerResult> =>
    invoke<OwnerResult>("run_owner_command", { planId, chosen: chosen ?? null }),
  /** Dev-data size history for the Growth chart. */
  spaceGrowth: (span: GrowthSpan): Promise<GrowthPayload> => invoke<GrowthPayload>("space_growth", { span }),
  /** Auto clean: last and next run, and the safe targets with their ticks. */
  autoCleanStatus: (): Promise<AutoCleanStatus> => invoke<AutoCleanStatus>("auto_clean_status"),
  /** Auto clean stops skipping a target the user put back from the Trash. */
  autoCleanInclude: (id: string): Promise<void> => invoke<void>("auto_clean_include", { id }),
  /** Check a folder for project build output; resolves to the cleaned absolute path. */
  checkReclaimRoot: (path: string): Promise<string> => invoke<string>("check_reclaim_root", { path }),
  /** Something moved dev data without the UI asking (an auto clean); reload. */
  onReclaimChanged: (handler: () => void): Promise<UnlistenFn> => listen<null>(EVENTS.reclaimChanged, () => handler()),
  /** A dev-data scan ended (the background one included); the cached overview is fresh, reload. */
  onReclaimMeasured: (handler: () => void): Promise<UnlistenFn> => listen<null>(EVENTS.reclaimMeasured, () => handler()),
  /** What Yardmaster moved to the Trash, newest first. */
  trashList: (): Promise<TrashPayload> => invoke<TrashPayload>("trash_list"),
  /** Put a batch back, or one item of it (`item` is its index). */
  restoreTrash: (batch: string, item: number | null): Promise<ReclaimResult> => invoke<ReclaimResult>("restore_trash", { batch, item }),
  /** The quiet line about the last auto clean. */
  popoverDiskNote: (): Promise<string | null> => invoke<string | null>("popover_disk_note"),
  /** Open the main window on Reclaim, on this target's page. */
  openReclaimTarget: (target: string | null): Promise<void> => invoke<void>("open_reclaim_target", { target }),
  /** Show the Trash in the file manager. Yardmaster never empties it. */
  revealTrash: (): Promise<void> => invoke<void>("reveal_trash"),
  /** Spotlight (macOS): measure the page (privacy list, counts, statuses). Takes a few seconds. */
  spotlightReport: (): Promise<SpotlightReport> => invoke<SpotlightReport>("spotlight_report"),
  /** The last measured page with the settings applied again, without counting (instant). */
  spotlightCached: (): Promise<SpotlightReport | null> => invoke<SpotlightReport | null>("spotlight_cached"),
  /** Turn the page on (nothing is chosen or applied). Turning off goes through `spotlightPlanOff` / `spotlightApplyOff`. */
  spotlightEnable: (): Promise<SpotlightReport> => invoke<SpotlightReport>("spotlight_enable"),
  /** Choose a folder to keep out, or unchoose it; nothing changes on the Mac until apply. */
  spotlightChoose: (path: string, on: boolean): Promise<SpotlightReport> => invoke<SpotlightReport>("spotlight_choose", { path, on }),
  /** Choose (or unchoose) several folders at once (a group switch); refused paths are skipped. */
  spotlightChooseMany: (paths: string[], on: boolean): Promise<SpotlightReport> => invoke<SpotlightReport>("spotlight_choose_many", { paths, on }),
  /** Forget unapplied choices: `chosen` goes back to what is applied. */
  spotlightDiscard: (): Promise<SpotlightReport> => invoke<SpotlightReport>("spotlight_discard"),
  /** Dry run of the pending changes. */
  spotlightPlan: (): Promise<SpotlightPlan> => invoke<SpotlightPlan>("spotlight_plan"),
  /** Apply the pending changes for these folders (each checked again). */
  spotlightApply: (paths: string[]): Promise<SpotlightApplyReport> => invoke<SpotlightApplyReport>("spotlight_apply", { paths }),
  /** Dry run of turning the page off: every entry Yardmaster added is removed. */
  spotlightPlanOff: (): Promise<SpotlightPlan> => invoke<SpotlightPlan>("spotlight_plan_off"),
  /** Turn the page off and remove Yardmaster's entries. */
  spotlightApplyOff: (): Promise<SpotlightApplyReport> => invoke<SpotlightApplyReport>("spotlight_apply_off"),
  /** Check a folder the user typed or dropped, for the Add folder sheet. */
  spotlightPreviewFolder: (input: string): Promise<SpotlightFolderPreview> => invoke<SpotlightFolderPreview>("spotlight_preview_folder", { input }),
  /** Add a folder by hand (listed under custom and chosen). */
  spotlightAddFolder: (input: string): Promise<SpotlightAddResult> => invoke<SpotlightAddResult>("spotlight_add_folder", { input }),
  /** Remove a hand-added folder from the list (its entry, if applied, becomes a pending include). */
  spotlightRemoveFolder: (path: string): Promise<SpotlightReport> => invoke<SpotlightReport>("spotlight_remove_folder", { path }),
  /** The impact box for the saved range. */
  spotlightImpact: (): Promise<SpotlightImpact> => invoke<SpotlightImpact>("spotlight_impact"),
  /** Save the impact range and return the box for it. */
  spotlightSetRange: (range: ImpactRange): Promise<SpotlightImpact> => invoke<SpotlightImpact>("spotlight_set_range", { range }),
  /** Open System Settings → Spotlight. */
  openSpotlightSettings: (): Promise<void> => invoke<void>("open_spotlight_settings"),
  /** The system folder picker for the Add folder sheet; null when cancelled. */
  spotlightPickFolder: (title: string): Promise<string | null> => invoke<string | null>("spotlight_pick_folder", { title }),
  /** Files dragged over this window and dropped (paths, on drop). */
  onWindowDragDrop: (handler: (event: WindowDrop) => void): Promise<UnlistenFn> =>
    getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      handler(p.type === "drop" ? { kind: "drop", paths: p.paths } : p.type === "leave" ? { kind: "leave", paths: [] } : { kind: "over", paths: [] });
    }),
  /** The page changed outside the view (an apply finished, the list was re-read). */
  onSpotlightChanged: (handler: () => void): Promise<UnlistenFn> => listen<null>(EVENTS.spotlightChanged, () => handler()),
  /** Yardmaster's own MCP server: the command, each installed agent's state, and its tools. */
  getMcpOverview: (): Promise<McpOverview> => invoke<McpOverview>("get_mcp_overview"),
  /** Dry run of adding Yardmaster's server to agents. */
  planMcpConnect: (to: Agent[]): Promise<WritePreview> => invoke<WritePreview>("plan_mcp_connect", { to }),
  /** Dry run of removing Yardmaster's server from agents. */
  planMcpDisconnect: (to: Agent[]): Promise<WritePreview> => invoke<WritePreview>("plan_mcp_disconnect", { to }),
  /** Turn one tool on or off in the config file; resolves with the new tool list. */
  setMcpToolEnabled: (tool: string, enabled: boolean): Promise<McpToolRow[]> => invoke<McpToolRow[]>("set_mcp_tool_enabled", { tool, enabled }),
  /** Start the server once, ask for its tools, stop it. */
  testMcpServer: (): Promise<McpTestResult> => invoke<McpTestResult>("test_mcp_server"),
  /** Dry run of copying an MCP server to other agents. */
  planMcpCopy: (request: McpCopyRequest): Promise<WritePreview> => invoke<WritePreview>("plan_mcp_copy", { request }),
  /** Dry run of linking skills into agents, or removing those links. */
  planSkillLinks: (request: SkillLinkRequest): Promise<WritePreview> => invoke<WritePreview>("plan_skill_links", { request }),
  /** Start each MCP server group once, ask for its tools, stop it (up to 10 s each). */
  checkMcpServers: (request: HealthRequest): Promise<HealthPayload> => invoke<HealthPayload>("check_mcp_servers", { request }),
  /** Dry run of installing a skill from GitHub. */
  planSkillInstall: (request: SkillInstallRequest): Promise<WritePreview> => invoke<WritePreview>("plan_skill_install", { request }),
  /** Installed skills whose GitHub source was recorded; read from disk, no network. */
  skillSources: (): Promise<SkillSourceView[]> => invoke<SkillSourceView[]>("skill_sources"),
  /** Ask GitHub whether those skills have a newer version; runs only on a click. */
  checkSkillUpdates: (request: SkillNamesRequest): Promise<SkillUpdateRow[]> => invoke<SkillUpdateRow[]>("check_skill_updates", { request }),
  /** Dry run of updating one skill (`spec` is its folder name). */
  planSkillUpdate: (request: SkillInstallRequest): Promise<WritePreview> => invoke<WritePreview>("plan_skill_update", { request }),
  /** Dry run of updating several skills. */
  planSkillUpdates: (request: SkillNamesRequest): Promise<WritePreview> => invoke<WritePreview>("plan_skill_updates", { request }),
  /** The text of an editable rule file, for the editor to start from. */
  readRuleFile: (request: RulePathRequest): Promise<RuleDocument> => invoke<RuleDocument>("read_rule_file", { request }),
  /** Dry run of replacing a rule file's text: a line diff. */
  planRuleEdit: (request: RuleEditRequest): Promise<WritePreview> => invoke<WritePreview>("plan_rule_edit", { request }),
  /** Dry run of making a drifted CLAUDE.md or GEMINI.md import the AGENTS.md next to it. */
  planDriftFix: (request: RulePathRequest): Promise<WritePreview> => invoke<WritePreview>("plan_drift_fix", { request }),
  /** The backups Yardmaster took of a rule file, newest first, each diffed against it now. */
  listRuleBackups: (request: RulePathRequest): Promise<RuleBackupsPayload> => invoke<RuleBackupsPayload>("list_rule_backups", { request }),
  /** Dry run of restoring a backup: an ordinary rule edit with the backup's text. */
  planRuleRestore: (request: RuleRestoreRequest): Promise<WritePreview> => invoke<WritePreview>("plan_rule_restore", { request }),
  /** Apply the previewed change; runs each agent's own command, which can take a while. */
  applyWrite: (planId: number): Promise<WriteResult> => invoke<WriteResult>("apply_write", { planId }),
};

export type Backend = typeof tauriBackend;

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
  getUsagePage,
  getNowUsage,
  priceStatus,
  setPricesEnabled,
  refreshPrices,
  getPriceView,
  onPricesChanged,
  updateStatus,
  checkForUpdate,
  installUpdate,
  openReleasePage,
  onUpdatesChanged,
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
  spotlightReport,
  spotlightCached,
  spotlightEnable,
  spotlightChoose,
  spotlightChooseMany,
  spotlightDiscard,
  spotlightPlan,
  spotlightApply,
  spotlightPlanOff,
  spotlightApplyOff,
  spotlightPreviewFolder,
  spotlightAddFolder,
  spotlightRemoveFolder,
  spotlightImpact,
  spotlightSetRange,
  openSpotlightSettings,
  spotlightPickFolder,
  onWindowDragDrop,
  onSpotlightChanged,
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

let settingsQueue: Promise<void> = Promise.resolve();

/**
 * Apply a partial `AppSettings` update sequentially against the backend's current
 * settings so rapid toggles compose cleanly instead of overwriting each other.
 */
export function patchSettings(
  patch: Partial<AppSettings> | ((current: AppSettings) => Partial<AppSettings>),
): Promise<void> {
  const task = settingsQueue.then(async () => {
    const { config } = await getConfig();
    const delta = typeof patch === "function" ? patch(config.app) : patch;
    await updateSettings({ ...config.app, ...delta });
  });
  settingsQueue = task.then(
    () => undefined,
    () => undefined,
  );
  return task;
}
