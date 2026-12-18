//! IPC commands exposed to the WebView.
//!
//! Every command is a thin wrapper over `yardmaster-core`, `yardmaster-agents`, or the poller
//! state. Stopping a
//! process goes through [`yardmaster_core::kill_safely`] (ports) or, via `yardmaster-agents`,
//! [`yardmaster_core::stop_process_safely`] (sessions, leftovers) like every other client.
//! Moving agent data goes through `yardmaster_agents::prune` only, moving dev data (caches,
//! build data) through `yardmaster_space::clean_safely` only, both into the system Trash;
//! changing what an agent loads (an MCP server, a skill link) goes through
//! `yardmaster_agents::write` only.

// Tauri's command macro requires `State` and `AppHandle` arguments by value.
#![allow(clippy::needless_pass_by_value)]

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_opener::OpenerExt;
use yardmaster_agents::hygiene::{scans, ScanLog, ScanRun};
use yardmaster_agents::Archive;
use yardmaster_core::{kill_safely, AppSettings, KillOptions, KillReport, MenuSlot};

use crate::agents_view::{self, AgentsPayload, StopSummary};
use crate::config_view::{
    self, ConfigPayload as AgentConfigPayload, ConfigRequest as AgentConfigRequest,
};
use crate::health_view::{self, HealthPayload, HealthRequest, Pick};
use crate::history::{self, ExportResult, SearchPayload, SessionCache};
use crate::hygiene_view::{
    self, AuditPayload, RiskCache, RisksPayload, RisksRequest, ScanStatus, SecretsPayload,
    SecretsRequest,
};
use crate::openers::{self, Opener};
use crate::poller::{ConfigPayload, Shared};
use crate::reclaim::{
    self, ArchivePayload, PendingPlan, PrunePreview, PruneRequest, ReclaimResult,
};
use crate::sessions::{self, SessionsPayload};
use crate::space_cache::{PendingClean, PendingOwner, SpaceCache};
use crate::space_view::{self, CleanPreview, SpacePayload, TargetDetail, TrashPayload};
use crate::usage_page::{self, UsagePage, UsagePageRequest};
use crate::usage_view::{self, UsagePayload, UsageRequest};
use crate::util::{blocking, next_plan_id};
use crate::vendor_archive_view::{self, VendorArchivesPayload};
use crate::view::{self, RowKey, SnapshotPayload};
use crate::write_view::{
    self, McpCopyRequest, PendingWrite, RuleBackupsPayload, RuleDocument, RuleEditRequest,
    RulePathRequest, RuleRestoreRequest, SkillInstallRequest, SkillLinkRequest, WritePlan,
    WritePreview, WriteResult,
};
use crate::{dashboard, explain, hygiene_schedule, menubar, shortcut, tray};
use yardmaster_agents::owner::{OwnerCommand, OwnerStatus};

type SharedState<'a> = State<'a, Arc<Shared>>;

/// Latest rows as known by the poller.
#[tauri::command]
pub fn get_snapshot(shared: SharedState<'_>) -> SnapshotPayload {
    shared.snapshot()
}

/// Ask the poller to scan immediately, re-read the limits, and send everything again.
#[tauri::command]
pub fn rescan(shared: SharedState<'_>) {
    shared.request_full_scan();
}

/// Hide the popover (Escape key).
#[tauri::command]
pub fn hide_window(app: AppHandle) {
    tray::hide(&app);
}

/// Quit the app (footer button).
#[tauri::command]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// App version and short git hash, for the line at the bottom of Settings.
#[derive(serde::Serialize)]
pub struct AppVersion {
    /// Cargo package version.
    pub version: &'static str,
    /// Short git hash the build was made from, or `unknown`.
    pub build: &'static str,
}

/// The running build, shown in Settings.
#[tauri::command]
#[must_use]
pub fn app_version() -> AppVersion {
    AppVersion {
        version: env!("CARGO_PKG_VERSION"),
        build: env!("YARDMASTER_GIT_HASH"),
    }
}

/// Keep the popover open when it loses focus.
#[tauri::command]
pub fn set_pinned(shared: SharedState<'_>, pinned: bool) {
    shared.set_pinned(pinned);
}

/// Reveal the working directory of a row in the file manager.
///
/// # Errors
///
/// Returns a message when the row is gone, has no directory, or the OS refuses.
#[tauri::command]
pub fn reveal_cwd(app: AppHandle, shared: SharedState<'_>, key: RowKey) -> Result<(), String> {
    let entry = shared.find(key).ok_or("that process is no longer listed")?;
    let cwd = entry
        .cwd
        .ok_or("no working directory known for that process")?;
    if !entry.cwd_exists {
        return Err("the working directory no longer exists".into());
    }
    app.opener()
        .reveal_item_in_dir(cwd)
        .map_err(|e| e.to_string())
}

/// Stop the process behind a row.
///
/// `force` is false on the first attempt: SIGTERM, wait, verify, and report. The UI then
/// offers a second, explicit force-stop that escalates to SIGKILL. The kill never
/// touches the protected list; that gate arrives with the week 4 confirmation dialog.
///
/// # Errors
///
/// Returns a message when the row is gone or the core reports a failure.
#[tauri::command]
pub async fn stop_port(
    shared: SharedState<'_>,
    key: RowKey,
    force: bool,
) -> Result<KillReport, String> {
    let entry = shared.find(key).ok_or("that process is no longer listed")?;
    let options = KillOptions {
        grace: Duration::from_secs(3),
        force_after_grace: force,
        kill_tree: true,
        allow_protected: false,
        protected: shared.config().protected,
    };
    let report = blocking(move || kill_safely(&entry, &options).map_err(|e| e.to_string())).await?;
    shared.request_scan();
    Ok(report)
}

/// Current config, its path, and any load or save error.
#[tauri::command]
pub fn get_config(shared: SharedState<'_>) -> ConfigPayload {
    shared.config_payload()
}

/// Set or clear (empty string / null) the label of a port.
///
/// # Errors
///
/// Returns the save error message; the change is still applied in memory.
#[tauri::command]
pub async fn set_label(
    app: AppHandle,
    shared: SharedState<'_>,
    key: RowKey,
    label: Option<String>,
) -> Result<(), String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        shared.update_config(&app, |c| {
            c.set_label(key.protocol, key.port, label.as_deref());
        })
    })
    .await
}

/// Pin or unpin a port. Returns the new state.
///
/// # Errors
///
/// Returns the save error message; the change is still applied in memory.
#[tauri::command]
pub async fn toggle_pin(
    app: AppHandle,
    shared: SharedState<'_>,
    key: RowKey,
) -> Result<bool, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || shared.update_config(&app, |c| c.toggle_pin(key.protocol, key.port))).await
}

/// Hide or unhide a port. Returns the new state.
///
/// # Errors
///
/// Returns the save error message; the change is still applied in memory.
#[tauri::command]
pub async fn toggle_hidden(
    app: AppHandle,
    shared: SharedState<'_>,
    key: RowKey,
) -> Result<bool, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || shared.update_config(&app, |c| c.toggle_hidden(key.protocol, key.port))).await
}

/// Serialises the writers of one secret file each, so two saves of the same key (which
/// can now overlap on the blocking pool) do not race on its temporary file. Different
/// secrets use different locks and still run in parallel.
static CLAUDE_KEY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static CURSOR_COOKIE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static GEMINI_COOKIE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Serialises [`update_settings`] transactions, which run on the blocking pool.
pub(crate) static SETTINGS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Replace the app settings. The shortcut is registered first; if the OS rejects it the
/// previous settings stay and the error is returned. Sizes are clamped, the window is
/// resized when they changed, and the tray is redrawn on the next tick.
///
/// # Errors
///
/// Returns a message when the shortcut is invalid or the config cannot be saved.
#[tauri::command]
pub async fn update_settings(
    app: AppHandle,
    shared: SharedState<'_>,
    settings: AppSettings,
) -> Result<(), String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        // The whole transaction — read the previous settings, make the OS changes, save —
        // runs under one lock. The UI sends the whole settings object, so two quick
        // changes used to read the same "previous", and the older one could be saved
        // last (and `config://changed` then pushed the UI back to it). The shortcut
        // unregister/register pair interleaved the same way.
        let _settings_guard = SETTINGS_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut settings = settings.clamped();
        let previous = shared.config().app;
        if settings.reclaim_roots != previous.reclaim_roots {
            // The WebView checks a root as it is typed; a root reaches the catalog only
            // through this check too, so the home folder or `/` is never a project root.
            let home = yardmaster_agents::paths::home().ok_or("no home folder known")?;
            settings.reclaim_roots = yardmaster_agents::reclaim::check_roots(
                &home,
                &previous.reclaim_roots,
                &settings.reclaim_roots,
            )?;
        }
        if settings.reclaim_exclude != previous.reclaim_exclude {
            // Same check as a project root: never the home folder or above it.
            let home = yardmaster_agents::paths::home().ok_or("no home folder known")?;
            settings.reclaim_exclude = yardmaster_agents::reclaim::check_roots(
                &home,
                &previous.reclaim_exclude,
                &settings.reclaim_exclude,
            )?;
        }
        if settings.shortcut != previous.shortcut {
            if let Err(e) = shortcut::apply(&app, settings.shortcut.as_deref()) {
                // Restore the old binding so the user is never left without one.
                let _ = shortcut::apply(&app, previous.shortcut.as_deref());
                return Err(e);
            }
        }
        if (settings.window_width, settings.window_height)
            != (previous.window_width, previous.window_height)
        {
            tray::apply_size(&app, settings.window_width, settings.window_height);
        }
        let folders_changed = (
            settings.reclaim_agent_folders,
            &settings.reclaim_roots,
            settings.reclaim_downloads,
            &settings.reclaim_exclude,
        ) != (
            previous.reclaim_agent_folders,
            &previous.reclaim_roots,
            previous.reclaim_downloads,
            &previous.reclaim_exclude,
        );
        let result = shared.update_config(&app, |c| c.app = settings.clone());
        if folders_changed {
            // In-memory folders changed even if saving to disk failed: rescan next time.
            app.state::<SpaceCache>().invalidate();
            let _ = app.emit(crate::reclaim_schedule::EVENT_CHANGED, ());
        }
        // No wake on a settings change: both workers read the settings *before* they wait,
        // so a wake would run one more request under the values the user just changed
        // away from (turning Cursor off would still call cursor.com once, Off would still
        // call api.anthropic.com, and Keychain Always -> Never would read once more under
        // Always), and it skips the documented 5- and 30-minute refresh floors. They
        // notice a change on their own tick (5 s).
        tray::refresh(
            &app,
            &shared.rows(),
            &shared.agents(),
            &settings,
            crate::poller::quota_hot(&shared.quota(), now_ms()),
        );
        result
    })
    .await
}

/// The menu-bar item as it would look with `slots` and the current numbers, for the
/// live preview in Settings. The slots are normalised the way the tray reads them (each
/// module once, the mark when empty), so the preview matches what gets drawn.
#[tauri::command]
pub fn menu_bar_preview(shared: SharedState<'_>, slots: Vec<MenuSlot>) -> menubar::Preview {
    let app = AppSettings {
        menu_bar: Some(slots),
        ..shared.config().app
    };
    menubar::preview(
        app.menu_bar(),
        tray::current_readings(&shared),
        app.tray_icon,
    )
}

/// Prompt describing a row, for the clipboard.
///
/// # Errors
///
/// Returns a message when the row is gone.
#[tauri::command]
pub fn explain_prompt(shared: SharedState<'_>, key: RowKey) -> Result<String, String> {
    let row = shared
        .find_row(key)
        .ok_or("that process is no longer listed")?;
    Ok(explain::prompt(&row, now_ms()))
}

/// Open the configured assistant with the prompt, or the configured search engine with
/// a query about the row, in the default browser. `target` is `assistant` or `search`.
///
/// # Errors
///
/// Returns a message when the row is gone, the target is unknown, or the OS refuses.
#[tauri::command]
pub fn explain_open(
    app: AppHandle,
    shared: SharedState<'_>,
    key: RowKey,
    target: &str,
) -> Result<(), String> {
    let row = shared
        .find_row(key)
        .ok_or("that process is no longer listed")?;
    let settings = shared.config().app;
    let url = match target {
        "assistant" => explain::assistant_url(settings.assistant, &explain::prompt(&row, now_ms())),
        "search" => explain::search_url(settings.search_engine, &explain::query(&row)),
        other => return Err(format!("unknown target '{other}'")),
    };
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

use crate::poller::now_ms;

/// Whether the app is registered to start at login.
///
/// # Errors
///
/// Returns the OS error message.
#[tauri::command]
pub async fn autostart_enabled(app: AppHandle) -> Result<bool, String> {
    blocking(move || app.autolaunch().is_enabled().map_err(|e| e.to_string())).await
}

/// Register or unregister start-at-login (LaunchAgent on macOS, registry on Windows,
/// XDG autostart entry on Linux).
///
/// # Errors
///
/// Returns the OS error message.
#[tauri::command]
pub async fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    blocking(move || {
        let manager = app.autolaunch();
        let result = if enabled {
            manager.enable()
        } else {
            manager.disable()
        }
        .map_err(|e| e.to_string());
        tray::sync_autostart(&app);
        result
    })
    .await
}

/// Editors and terminals installed on this machine.
///
/// # Errors
///
/// Returns a message when the blocking task fails to run.
#[tauri::command]
pub async fn list_openers() -> Result<Vec<Opener>, String> {
    blocking(|| Ok(openers::available())).await
}

/// Open the row's working directory in an editor or terminal.
///
/// Async and off the main thread: checking a folder under `~/Desktop`, `~/Documents`,
/// or `~/Downloads` can raise a macOS privacy prompt that blocks the caller until the
/// user answers, and on the main thread that would freeze every window meanwhile.
///
/// # Errors
///
/// Returns a message when the row is gone, has no directory, or the app cannot be run.
#[tauri::command]
pub async fn open_in(shared: SharedState<'_>, key: RowKey, opener: String) -> Result<(), String> {
    let entry = shared.find(key).ok_or("that process is no longer listed")?;
    let cwd = entry
        .cwd
        .filter(|_| entry.cwd_exists)
        .ok_or("no working directory known for that process")?;
    blocking(move || openers::open(&opener, &cwd)).await
}

/// Stop every dev server shown by default (not hidden, not protected, same user).
/// Graceful unless `force`; the caller confirms in the UI first.
///
/// # Errors
///
/// Returns a message when the core fails for one of the targets.
#[tauri::command]
pub async fn stop_all_dev(shared: SharedState<'_>, force: bool) -> Result<Vec<KillReport>, String> {
    let config = shared.config();
    let targets: Vec<_> = shared
        .rows()
        .into_iter()
        .filter(view::is_shown)
        .map(|r| r.entry)
        .filter(|e| e.same_user && !e.classification.protected_by_default)
        .collect();
    let options = KillOptions {
        grace: Duration::from_secs(3),
        force_after_grace: force,
        kill_tree: true,
        allow_protected: false,
        protected: config.protected,
    };
    let result = blocking(move || {
        targets
            .iter()
            .map(|e| kill_safely(e, &options).map_err(|err| err.to_string()))
            .collect::<Result<Vec<_>, _>>()
    })
    .await;
    // Always rescan even if a later target errored after earlier ones were stopped.
    shared.request_scan();
    result
}

/// Open (or focus) the main window, optionally on a tab.
///
/// # Errors
///
/// Returns a message when the window cannot be created or shown.
#[tauri::command]
pub fn open_dashboard(app: AppHandle, tab: Option<String>) -> Result<(), String> {
    dashboard::open(&app, tab.as_deref()).map_err(|e| e.to_string())
}

/// The tab (and Reclaim page) the main window was opened on, once; `None` afterwards.
#[tauri::command]
pub fn take_dashboard_tab(
    pending: State<'_, dashboard::PendingTab>,
) -> Option<dashboard::TabRequest> {
    pending.take()
}

/// Scan every agent's session files (read-only) for the History and Reclaim views.
///
/// # Errors
///
/// Returns a message when the blocking scan task fails to run.
#[tauri::command]
pub async fn list_sessions(app: AppHandle) -> Result<SessionsPayload, String> {
    blocking(move || {
        let started = Instant::now();
        let generation = app.state::<SessionCache>().generation();
        let scan = yardmaster_agents::scan_all();
        app.state::<SessionCache>()
            .store_from(generation, scan.sessions.clone());
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let home = yardmaster_agents::paths::home();
        Ok(sessions::payload(
            scan,
            now_ms,
            duration_ms,
            home.as_deref(),
        ))
    })
    .await
}

/// The relay line for Claude Code's statusLine (with this app's own path) and whether a
/// reading has arrived.
///
/// # Errors
///
/// Returns a message when the app's own path is unknown.
#[tauri::command]
pub async fn limits_relay() -> Result<crate::relay::RelayStatus, String> {
    blocking(|| {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let data = yardmaster_core::config::data_dir();
        let claude = yardmaster_agents::ConfigRoots::detect().and_then(|r| r.claude);
        Ok(crate::relay::status(
            &exe,
            data.as_deref(),
            claude.as_deref(),
            now_ms(),
        ))
    })
    .await
}

/// The dry run of setting up (or, with `undo`, removing) the status line relay in
/// Claude Code's `settings.json`. Writes nothing; keeps the plan so `apply_write` runs
/// exactly what was shown.
///
/// # Errors
///
/// Returns a message when Claude Code's folder or the app's own path is unknown,
/// `settings.json` is a link, too large, or unreadable, no backup folder is known, or
/// the task fails.
#[tauri::command]
pub async fn plan_statusline(
    pending: State<'_, PendingWrite>,
    undo: bool,
) -> Result<WritePreview, String> {
    let (plan, backups) = blocking(move || {
        let backups = rule_backups()?;
        let claude = yardmaster_agents::ConfigRoots::detect()
            .and_then(|r| r.claude)
            .ok_or_else(|| "Claude Code's folder is not known".to_owned())?;
        let plan = if undo {
            yardmaster_agents::write::plan_statusline_unrelay(&claude)
        } else {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            yardmaster_agents::write::plan_statusline_relay(&claude, &exe)
        }
        .map_err(|e| e.to_string())?;
        Ok((plan, backups))
    })
    .await?;
    let plan_id = next_plan_id();
    let shown = write_view::statusline_preview(
        plan_id,
        &plan,
        &backups,
        yardmaster_agents::paths::home().as_deref(),
    );
    pending.store(
        plan_id,
        WritePlan::StatusLine {
            plan: Box::new(plan),
            backups,
        },
    );
    Ok(shown)
}

/// The main window's Usage page for one range and Count preset, from the same sessions
/// and ledger as [`get_usage`].
///
/// # Errors
///
/// Returns a message when the blocking task fails to run.
#[tauri::command]
pub async fn get_usage_page(
    app: AppHandle,
    request: UsagePageRequest,
) -> Result<UsagePage, String> {
    blocking(move || {
        let now = now_ms();
        let sessions = usage_view::recorded(&app.state::<SessionCache>().get(), now);
        let detail =
            yardmaster_agents::usage_detail::detail(&sessions, &usage_page::options(&request));
        let home = yardmaster_agents::paths::home();
        let stored =
            yardmaster_agents::all_limits(None, yardmaster_core::config::data_dir().as_deref());
        let settings = app.state::<Arc<Shared>>().config().app;
        let mut page = usage_page::page(
            &detail,
            &sessions,
            &request,
            now,
            home.as_deref(),
            &stored,
            usage_view::Display::of(&settings),
        );
        page.limits = usage_view::arrange_windows(
            usage_view::order_limits(page.limits, &settings.limits_order),
            &settings.limits_windows_order,
            &settings.limits_windows_hidden,
        );
        Ok(page)
    })
    .await
}

/// Tokens agents used in a period, from the sessions of the last `list_sessions` merged
/// with the usage ledger (recorded here, the app being its only writer).
///
/// # Errors
///
/// Returns a message when the blocking task fails to run.
#[tauri::command]
pub async fn get_usage(app: AppHandle, request: UsageRequest) -> Result<UsagePayload, String> {
    blocking(move || {
        // The usage ledger keeps sessions whose transcripts were deleted since.
        let sessions = usage_view::recorded(&app.state::<SessionCache>().get(), now_ms());
        let report = yardmaster_agents::usage(&sessions, &usage_view::options(&request));
        let home = yardmaster_agents::paths::home();
        // Claude Code's, Cursor's, and Gemini's stored readings; Codex's comes with the
        // report.
        let stored =
            yardmaster_agents::all_limits(None, yardmaster_core::config::data_dir().as_deref());
        let settings = app.state::<Arc<Shared>>().config().app;
        let display = usage_view::Display::of(&settings);
        let mut payload = usage_view::payload(
            &report,
            &sessions,
            &request,
            now_ms(),
            home.as_deref(),
            &stored,
            display,
        );
        payload.limits = usage_view::arrange_windows(
            usage_view::order_limits(payload.limits, &settings.limits_order),
            &settings.limits_windows_order,
            &settings.limits_windows_hidden,
        );
        Ok(payload)
    })
    .await
}

/// Today's tokens by local hour, in total and per agent, with yesterday's total, for the
/// Now tab's "Usage & limits"; same sessions, ledger, and counting as [`get_usage_page`].
///
/// # Errors
///
/// Returns a message when the blocking task fails to run.
#[tauri::command]
pub async fn get_now_usage(app: AppHandle) -> Result<crate::now_usage::NowUsage, String> {
    blocking(move || {
        let sessions = usage_view::recorded(&app.state::<SessionCache>().get(), now_ms());
        let detail =
            yardmaster_agents::usage_detail::detail(&sessions, &crate::now_usage::options());
        Ok(crate::now_usage::now_usage(&detail))
    })
    .await
}

/// What each agent loads from disk (MCP servers, skills, rules, hooks, permissions),
/// read fresh from their files. Named apart from `get_config`, which is the app's own
/// settings.
///
/// # Errors
///
/// Returns a message when no home directory is known or the blocking task fails.
#[tauri::command]
pub async fn get_agent_config(
    app: AppHandle,
    request: AgentConfigRequest,
) -> Result<AgentConfigPayload, String> {
    blocking(move || {
        let sessions = app.state::<SessionCache>().get();
        let inv = yardmaster_agents::inventory_for(&sessions)
            .ok_or_else(|| "no home directory known".to_owned())?;
        let home = yardmaster_agents::paths::home();
        Ok(config_view::payload(&inv, &request, home.as_deref()))
    })
    .await
}

/// How often each MCP server and skill was used in the last 30 days, counted from
/// the transcripts (read-only; counts only, never transcript text). Slow on a large
/// history, so the view asks for it on a click.
///
/// # Errors
///
/// Returns a message when no home directory is known or the blocking task fails.
#[tauri::command]
pub async fn get_config_usage(app: AppHandle) -> Result<config_view::UsagePayload, String> {
    blocking(move || {
        let sessions = app.state::<SessionCache>().get();
        let inv = yardmaster_agents::inventory_for(&sessions)
            .ok_or_else(|| "no home directory known".to_owned())?;
        let started = Instant::now();
        let usage = yardmaster_agents::config::usage(&inv, &sessions);
        Ok(config_view::usage_payload(
            &inv,
            &usage,
            started.elapsed().as_secs(),
        ))
    })
    .await
}

/// Scan every transcript and configuration file for credentials (read-only). The values
/// never leave the scanner: rows carry masked previews. A scan of every agent is added
/// to the scan record (`yardmaster_agents::hygiene::scans`, fingerprints and counts
/// only), which marks the groups not seen before; a scan of one agent only reads it.
///
/// # Errors
///
/// Returns a message when no home directory is known or the blocking task fails.
#[tauri::command]
pub async fn scan_secrets(
    app: AppHandle,
    request: SecretsRequest,
) -> Result<SecretsPayload, String> {
    blocking(move || {
        let full = request.agent.is_none();
        let sessions = hygiene_view::select(&app.state::<SessionCache>().get(), &request);
        let running = full.then(hygiene_schedule::Running::begin);
        let (report, ms) = hygiene_schedule::scan(&sessions, 0);
        let data_dir = yardmaster_core::config::data_dir();
        let log = match (&data_dir, full) {
            (Some(d), true) => {
                let entry = ScanRun::from_report(&report, now_ms(), ms, false);
                scans::record(d, entry).unwrap_or_else(|e| {
                    eprintln!("yardmaster: hygiene scan record: {e}");
                    ScanLog::load(d)
                })
            }
            (Some(d), false) => ScanLog::load(d),
            (None, _) => ScanLog::default(),
        };
        drop(running);
        let setting = app.state::<Arc<Shared>>().config().app.hygiene_scan;
        let status =
            hygiene_view::scan_status(&log, setting, hygiene_schedule::is_running(), now_ms());
        let home = yardmaster_agents::paths::home();
        Ok(hygiene_view::secrets_payload(
            &report,
            &sessions,
            ms,
            home.as_deref(),
            &log,
            status,
        ))
    })
    .await
}

/// The scan record for the Hygiene view: the last full scan, what was new, and when
/// the schedule runs next (read-only).
///
/// # Errors
///
/// Returns a message when the blocking task fails to run.
#[tauri::command]
pub async fn hygiene_scan_status(shared: SharedState<'_>) -> Result<ScanStatus, String> {
    let settings = shared.config().app;
    blocking(move || Ok(hygiene_schedule::status(&settings))).await
}

/// What one session did, from its tool calls (read-only).
///
/// # Errors
///
/// Returns a message when the session is gone, its transcript cannot be read, or the
/// task fails.
#[tauri::command]
pub async fn audit_session(app: AppHandle, key: String) -> Result<AuditPayload, String> {
    blocking(move || {
        let sessions = app.state::<SessionCache>().get();
        let session = sessions
            .iter()
            .find(|s| sessions::key(s) == key)
            .ok_or("that session is no longer listed; scan again")?;
        let audit = yardmaster_agents::hygiene::audit(session).map_err(|e| e.to_string())?;
        let home = yardmaster_agents::paths::home();
        Ok(hygiene_view::audit_payload(
            session,
            &audit,
            home.as_deref(),
        ))
    })
    .await
}

/// Risky actions across every agent and session in a window (Hygiene → Risks), from
/// the sessions of the last scan. Each session's audit is cached until its file
/// changes.
///
/// # Errors
///
/// Returns a message when the task fails to run.
#[tauri::command]
pub async fn list_risks(app: AppHandle, request: RisksRequest) -> Result<RisksPayload, String> {
    blocking(move || {
        let started = Instant::now();
        let sessions = app.state::<SessionCache>().get();
        let now = now_ms();
        let days = hygiene_view::risk_days(&request);
        let options = hygiene_view::risk_options(&request, now);
        let picked =
            yardmaster_agents::hygiene::risks::sessions_in_window(&sessions, options.since_ms);
        let (read, unreadable) = app.state::<RiskCache>().read(
            &sessions,
            &picked,
            yardmaster_agents::hygiene::risks::read_many,
        );
        let refs: Vec<(usize, &yardmaster_agents::hygiene::SessionRisks)> =
            read.iter().map(|(i, r)| (*i, r.as_ref())).collect();
        let feed = yardmaster_agents::hygiene::risk_feed(&sessions, &refs, unreadable, &options);
        let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let home = yardmaster_agents::paths::home();
        Ok(hygiene_view::risks_payload(
            &feed,
            &sessions,
            days,
            ms,
            now,
            home.as_deref(),
        ))
    })
    .await
}

/// Search the prompts and replies of the sessions from the last `list_sessions`.
///
/// # Errors
///
/// Returns a message when the query is too short or the search task fails to run.
#[tauri::command]
pub async fn search_sessions(app: AppHandle, query: String) -> Result<SearchPayload, String> {
    if query.trim().chars().count() < 2 {
        return Err("type at least 2 characters".into());
    }
    blocking(move || {
        let sessions = app.state::<SessionCache>().get();
        Ok(history::search(&sessions, &query))
    })
    .await
}

/// Write one session as Markdown into the Downloads folder (never overwriting) and
/// reveal the file. `redact` is true unless the user turned it off for this export.
///
/// # Errors
///
/// Returns a message when the session is gone, its transcript cannot be read, or the
/// file cannot be written.
#[tauri::command]
pub async fn export_session(
    app: AppHandle,
    key: String,
    redact: bool,
) -> Result<ExportResult, String> {
    let dir = app
        .path()
        .download_dir()
        .or_else(|_| app.path().home_dir())
        .map_err(|e| e.to_string())?;
    let handle = app.clone();
    let path = blocking(move || {
        let sessions = handle.state::<SessionCache>().get();
        let session = sessions
            .iter()
            .find(|s| sessions::key(s) == key)
            .ok_or("that session is no longer listed; scan again")?;
        history::export(session, redact, &dir)
    })
    .await?;
    // Revealing is a convenience; the file is written either way.
    let _ = app.opener().reveal_item_in_dir(&path);
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let folder = path
        .parent()
        .and_then(|p| p.file_name())
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    Ok(ExportResult {
        path: path.display().to_string(),
        message: format!(
            "Saved {name} to {folder}{}",
            if redact { "" } else { " (not redacted)" }
        ),
    })
}

/// Latest live agent sessions as known by the poller.
#[tauri::command]
pub fn get_agents(shared: SharedState<'_>) -> AgentsPayload {
    shared.agents()
}

/// Every tool's plan limits as the popover lists them (the poller's last readings).
#[tauri::command]
pub fn get_limits(shared: SharedState<'_>) -> Vec<crate::usage_view::Limits> {
    shared.limits()
}

/// What the Claude limits worker last did and which sources it can use.
#[tauri::command]
pub fn claude_limits_status(shared: SharedState<'_>) -> crate::claude_fetch::ClaudeFetchStatus {
    shared.claude_fetch().status()
}

/// Read Claude Code's limits now from the chosen source. A click: it may read the
/// Keychain (when Settings allow it on click) and run the CLI regardless of its floor.
/// Returns at once; the result comes with the next limits event.
#[tauri::command]
pub fn refresh_claude_limits(shared: SharedState<'_>) {
    shared.claude_fetch().request(true);
}

/// Save a pasted claude.ai session key for the Web source, or remove it with `None`.
/// The key is never sent back.
///
/// # Errors
///
/// Returns a message when the text holds no session key or the file cannot be written.
#[tauri::command]
pub async fn set_claude_session_key(
    shared: SharedState<'_>,
    key: Option<String>,
) -> Result<(), String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        let dir = yardmaster_core::config::data_dir()
            .ok_or_else(|| "No data folder to keep the key in.".to_owned())?;
        let _one = CLAUDE_KEY_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        yardmaster_agents::claude_limits::save_session_key(&dir, key.as_deref())
            .map_err(|e| e.to_string())?;
        shared.claude_fetch().request(false);
        Ok(())
    })
    .await
}

/// What the Cursor and Codex reset-credits worker last did and can use.
#[tauri::command]
pub fn vendor_limits_status(shared: SharedState<'_>) -> crate::vendor_fetch::VendorFetchStatus {
    shared.vendor_fetch().status()
}

/// Ask cursor.com, Gemini, and chatgpt.com now, for whichever Settings turn on; only
/// `agent`'s vendor when given (a card's own Refresh: `cursor`, `gemini-cli`,
/// `antigravity`, `codex`). Returns at once; the result comes with the next limits
/// event.
#[tauri::command]
pub fn refresh_vendor_limits(shared: SharedState<'_>, agent: Option<String>) {
    let vendor = agent
        .as_deref()
        .and_then(crate::vendor_fetch::Vendor::of_agent);
    shared.vendor_fetch().request_for(vendor, true);
}

/// Save a pasted cursor.com cookie for Cursor's Cookie source, or remove it with
/// `None`. The cookie is never sent back.
///
/// # Errors
///
/// Returns a message when the text holds no cookie or the file cannot be written.
#[tauri::command]
pub async fn set_cursor_cookie(
    shared: SharedState<'_>,
    cookie: Option<String>,
) -> Result<(), String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        let dir = yardmaster_core::config::data_dir()
            .ok_or_else(|| "No data folder to keep the cookie in.".to_owned())?;
        let _one = CURSOR_COOKIE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        yardmaster_agents::cursor_limits::save_cookie(&dir, cookie.as_deref())
            .map_err(|e| e.to_string())?;
        shared.vendor_fetch().request(false);
        Ok(())
    })
    .await
}

/// Save a pasted gemini.google.com cookie for Gemini's web source, or remove it with
/// `None`. The cookie is never sent back.
///
/// # Errors
///
/// Returns a message when the text holds no cookie or the file cannot be written.
#[tauri::command]
pub async fn set_gemini_cookie(
    shared: SharedState<'_>,
    cookie: Option<String>,
) -> Result<(), String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        let dir = yardmaster_core::config::data_dir()
            .ok_or_else(|| "No data folder to keep the cookie in.".to_owned())?;
        let _one = GEMINI_COOKIE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        yardmaster_agents::gemini_limits::save_cookie(&dir, cookie.as_deref())
            .map_err(|e| e.to_string())?;
        shared.vendor_fetch().request(false);
        Ok(())
    })
    .await
}

fn agent_stop_options(shared: &Shared, force: bool) -> KillOptions {
    KillOptions {
        grace: Duration::from_secs(3),
        force_after_grace: force,
        kill_tree: true,
        allow_protected: false,
        protected: shared.config().protected,
    }
}

/// End a live agent session and every process it started. Graceful unless `force`;
/// the UI confirms first. Sessions hosted by the Claude desktop app are refused.
///
/// # Errors
///
/// Returns a message when the session is gone, is refused, or the task fails.
#[tauri::command]
pub async fn end_agent_session(
    shared: SharedState<'_>,
    key: String,
    force: bool,
) -> Result<StopSummary, String> {
    let session = shared
        .agents()
        .rows
        .into_iter()
        .find(|r| r.key == key)
        .map(|r| r.live)
        .ok_or("that session is no longer running")?;
    let options = agent_stop_options(&shared, force);
    let reports = blocking(move || {
        yardmaster_agents::end_session(&session, &options).map_err(|e| e.to_string())
    })
    .await?;
    shared.request_scan();
    Ok(agents_view::stop_summary(&reports))
}

/// What `focus_agent_session` brought to the front.
#[derive(serde::Serialize)]
pub struct FocusedPayload {
    /// `the iTerm2 tab`, `VS Code`, …
    pub what: String,
    /// The exact tab or pane, not just the application.
    pub exact: bool,
}

/// Bring the terminal hosting a live agent session to the front.
///
/// # Errors
///
/// Returns a message when the session is gone or its terminal cannot be focused.
#[tauri::command]
pub async fn focus_session(shared: SharedState<'_>, key: String) -> Result<FocusedPayload, String> {
    let session = find_live(&shared, &key)?;
    blocking(move || focus_live(&session)).await
}

fn find_live(shared: &Shared, key: &str) -> Result<yardmaster_agents::LiveSession, String> {
    shared
        .agents()
        .rows
        .into_iter()
        .find(|r| r.key == key)
        .map(|r| r.live)
        .ok_or_else(|| "that session is no longer running".to_owned())
}

fn focus_live(session: &yardmaster_agents::LiveSession) -> Result<FocusedPayload, String> {
    let focused = yardmaster_agents::focus_session(session).map_err(|e| e.to_string())?;
    Ok(FocusedPayload {
        what: focused.what,
        exact: focused.exact,
    })
}

/// Bring the terminal of the session with `key` to the front; blocking, for callers that
/// are not async (the tray menu).
///
/// # Errors
///
/// Returns a message when the session is gone or its terminal cannot be focused.
pub fn focus_by_key(shared: &Shared, key: &str) -> Result<FocusedPayload, String> {
    focus_live(&find_live(shared, key)?)
}

/// Stop leftovers of ended sessions: the ones in `keys`, or every sweepable one when
/// `keys` is null ("Stop all"). Graceful unless `force`; the UI confirms first.
///
/// # Errors
///
/// Returns a message when nothing matches or the task fails.
#[tauri::command]
pub async fn stop_leftovers(
    shared: SharedState<'_>,
    keys: Option<Vec<String>>,
    force: bool,
) -> Result<StopSummary, String> {
    let rows = shared.agents().leftovers;
    let options = agent_stop_options(&shared, force);
    let reports = blocking(move || {
        Ok(match keys {
            Some(keys) => rows
                .iter()
                .filter(|r| keys.contains(&r.key) && r.display.stoppable)
                .map(|r| yardmaster_agents::stop_leftover(&r.leftover, &options))
                .collect::<Vec<_>>(),
            None => yardmaster_agents::sweep(rows.iter().map(|r| &r.leftover), &options),
        })
    })
    .await?;
    if reports.is_empty() {
        return Err("those processes are no longer listed".into());
    }
    shared.request_scan();
    Ok(agents_view::stop_summary(&reports))
}

fn trash() -> Result<yardmaster_space::Trash, String> {
    yardmaster_space::Trash::default_location()
        .ok_or_else(|| "no home or data folder for the Trash".to_owned())
}

fn archive() -> Result<Archive, String> {
    Archive::default_location().ok_or_else(|| "no data directory for the archive".to_owned())
}

/// The Reclaim dry run: scan stored sessions, pick the ones `request` selects, refuse
/// what must stay, and keep the plan so `run_prune` executes exactly what was shown.
///
/// # Errors
///
/// Returns a message when no archive location is known or the task fails.
#[tauri::command]
pub async fn preview_prune(
    pending: State<'_, PendingPlan>,
    request: PruneRequest,
) -> Result<PrunePreview, String> {
    let trash = trash()?;
    let plan = blocking(move || {
        let scan = yardmaster_agents::scan_all();
        Ok(yardmaster_agents::plan_prune(
            &yardmaster_agents::Roots::default_locations(),
            &scan.sessions,
            &request.selection(),
        ))
    })
    .await?;
    let plan_id = next_plan_id();
    let home = yardmaster_agents::paths::home();
    let shown = reclaim::preview(
        &plan,
        plan_id,
        now_ms() / 1000,
        trash.bin(),
        home.as_deref(),
    );
    pending.store(plan_id, plan);
    Ok(shown)
}

/// Move the previewed items to the Trash (`prune_safely` checks each again).
///
/// # Errors
///
/// Returns a message when `plan_id` is not the latest preview or the task fails.
#[tauri::command]
pub async fn run_prune(
    app: AppHandle,
    pending: State<'_, PendingPlan>,
    cache: State<'_, SpaceCache>,
    plan_id: u64,
) -> Result<ReclaimResult, String> {
    let plan = pending.take_or_stale(plan_id)?;
    let trash = trash()?;
    let report = blocking(move || Ok(yardmaster_agents::prune_safely(&plan, &trash))).await?;
    let shown = reclaim::prune_result(&report);
    if shown.result != "nothing" {
        // Agent folders may be Reclaim targets, and the Trash total changed.
        reclaim_changed(&app, &cache);
    }
    Ok(shown)
}

/// Archived batches, newest first.
///
/// # Errors
///
/// Returns a message when no archive location is known or the task fails.
#[tauri::command]
pub async fn get_archive() -> Result<ArchivePayload, String> {
    let archive = archive()?;
    blocking(move || {
        let (batches, notes) = archive.batches();
        let home = yardmaster_agents::paths::home();
        Ok(reclaim::archive_payload(
            &batches,
            notes,
            archive.root(),
            now_ms() / 1000,
            home.as_deref(),
        ))
    })
    .await
}

/// Chats the agents archived themselves (Codex `archived_sessions/`, OpenCode's
/// archived sessions), counted read-only.
///
/// # Errors
///
/// Returns a message when the blocking task fails to run.
#[tauri::command]
pub async fn vendor_archives() -> Result<VendorArchivesPayload, String> {
    blocking(|| {
        let roots = yardmaster_agents::Roots::default_locations();
        let opencode = yardmaster_agents::paths::opencode_root();
        let found = yardmaster_agents::vendor_archives(&roots, opencode.as_deref());
        let home = yardmaster_agents::paths::home();
        Ok(vendor_archive_view::payload(
            &found,
            now_ms() / 1000,
            home.as_deref(),
        ))
    })
    .await
}

/// Move an archived batch back where it came from (never overwrites).
///
/// # Errors
///
/// Returns a message when the batch is unknown or unreadable, or the task fails.
#[tauri::command]
pub async fn restore_archive(
    app: AppHandle,
    cache: State<'_, SpaceCache>,
    id: String,
) -> Result<ReclaimResult, String> {
    let archive = archive()?;
    let report = blocking(move || archive.restore(&id).map_err(|e| e.to_string())).await?;
    let shown = reclaim::restore_result(&report);
    if shown.result != "nothing" {
        reclaim_changed(&app, &cache);
    }
    Ok(shown)
}

/// Delete archived batches for good: the ones in `ids`, or all of them when null. The
/// UI confirms first.
///
/// # Errors
///
/// Returns a message when the task fails; per-batch errors are in the result.
#[tauri::command]
pub async fn empty_archive(
    app: AppHandle,
    cache: State<'_, SpaceCache>,
    ids: Option<Vec<String>>,
) -> Result<ReclaimResult, String> {
    let archive = archive()?;
    let shown = blocking(move || {
        let ids = ids.unwrap_or_else(|| archive.batches().0.into_iter().map(|b| b.id).collect());
        let results: Vec<_> = ids.iter().map(|id| archive.purge(id)).collect();
        Ok(reclaim::purge_result(&results))
    })
    .await?;
    if shown.result != "nothing" {
        reclaim_changed(&app, &cache);
    }
    Ok(shown)
}

/// This machine for the dev-data catalog, with the project folders and Downloads
/// choice from the settings.
fn space_env(app: &AppSettings) -> Result<yardmaster_space::Env, String> {
    yardmaster_agents::reclaim::reclaim_env(app).ok_or_else(|| "no home folder known".to_owned())
}

/// Checks a folder the user wants Reclaim to look for project build output in and
/// returns it as it is stored (`~/code`).
///
/// # Errors
///
/// Returns a sentence for the user when the folder is missing, not a folder, not a
/// full path, or the home folder or above it.
#[tauri::command]
pub async fn check_reclaim_root(path: String) -> Result<String, String> {
    blocking(move || {
        let env =
            yardmaster_space::Env::current().ok_or_else(|| "no home folder known".to_owned())?;
        yardmaster_agents::reclaim::check_root(&env.home, &path)
    })
    .await
}

/// Something moved into or out of the Trash: the next overview scans again, and every
/// window's Reclaim readouts (sidebar, Now Disk tile, popover, Trash list) reload.
fn reclaim_changed(app: &AppHandle, cache: &SpaceCache) {
    cache.invalidate();
    app.state::<SessionCache>().invalidate();
    crate::agent_data_map::invalidate();
    let _ = app.emit(crate::reclaim_schedule::EVENT_CHANGED, ());
}

/// Dev data changed in the targets the cache was told about (`patch` or `touch`): every
/// window's Reclaim readouts reload at once from the patched report, and those targets
/// are measured again in the background, merged in, and announced with
/// `reclaim://measured`.
fn space_changed(app: &AppHandle, cache: &SpaceCache, settings: AppSettings) {
    let _ = app.emit(crate::reclaim_schedule::EVENT_CHANGED, ());
    let cache = cache.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Ok(env) = space_env(&settings) else {
            return;
        };
        let targets = yardmaster_space::catalog(&env);
        cache.refresh(&env, &targets, 0);
    });
}

/// The report a Reclaim view shows: the cached one at any age (one an hour old is
/// measured again in the background, and the view hears `reclaim://measured`), or a
/// new scan when there is none.
fn view_report(
    cache: &SpaceCache,
    env: &yardmaster_space::Env,
    targets: &[yardmaster_space::Target],
    settings: &AppSettings,
) -> Arc<yardmaster_space::SpaceReport> {
    let Some((report, old)) = cache.for_view(now_ms()) else {
        return cache.get(env, targets, false, now_ms());
    };
    if old {
        if let Some(slot) = cache.queue() {
            let cache = cache.clone();
            let settings = settings.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _slot = slot;
                let Ok(env) = space_env(&settings) else {
                    return;
                };
                let targets = yardmaster_space::catalog(&env);
                let report = cache.get(&env, &targets, false, now_ms());
                crate::reclaim_schedule::record_history(&report);
            });
        }
    }
    report
}

/// The disk card with free space read now, not when the report was measured.
fn fresh_disk(payload: &mut SpacePayload, home: &std::path::Path) {
    if let Some(disk) = yardmaster_space::disk::disk_for(home) {
        payload.disk = Some(space_view::disk_view(&disk));
    }
}

/// Bytes Yardmaster's moves still hold in the Trash, from one reading of the journal.
fn trash_bytes(batches: &[yardmaster_space::TrashBatch]) -> u64 {
    batches.iter().map(|b| b.bytes_in_trash).sum()
}

/// Reclaim's overview: dev data on this disk by group and class. Reuses the last scan
/// while it is under an hour old unless `rescan` is set.
///
/// # Errors
///
/// Returns a message when no home folder is known or the task fails.
#[tauri::command]
pub async fn space_overview(
    shared: State<'_, Arc<Shared>>,
    cache: State<'_, SpaceCache>,
    rescan: bool,
) -> Result<SpacePayload, String> {
    let reclaim = shared.config().app;
    let cache = cache.inner().clone();
    blocking(move || {
        let env = space_env(&reclaim)?;
        let targets = yardmaster_space::catalog(&env);
        let report = if rescan {
            cache.get(&env, &targets, true, now_ms())
        } else {
            view_report(&cache, &env, &targets, &reclaim)
        };
        crate::reclaim_schedule::record_history(&report);
        let batches = yardmaster_space::Trash::default_location()
            .map(|t| t.batches().0)
            .unwrap_or_default();
        let mut shown = space_view::overview(
            &report,
            trash_bytes(&batches),
            cache.is_measuring(),
            now_ms(),
        );
        shown.freed = space_view::freed(&batches, now_ms());
        fresh_disk(&mut shown, &env.home);
        Ok(shown)
    })
    .await
}

/// Reclaim's growth chart: one bar per day, week, or month of the recorded history,
/// split by class, and the targets that grew fastest. Never scans.
///
/// # Errors
///
/// Returns a message when no home folder is known or the task fails.
#[tauri::command]
pub async fn space_growth(
    shared: State<'_, Arc<Shared>>,
    cache: State<'_, SpaceCache>,
    span: yardmaster_space::history::Span,
) -> Result<space_view::GrowthPayload, String> {
    let reclaim = shared.config().app;
    let cache = cache.inner().clone();
    blocking(move || {
        let env = space_env(&reclaim)?;
        let targets = yardmaster_space::catalog(&env);
        let points = yardmaster_space::history::History::default_location()
            .map(|h| h.load())
            .unwrap_or_default();
        let today_text = yardmaster_agents::usage::local_format(now_ms(), "%Y-%m-%d");
        let today = yardmaster_space::history::day_number(&today_text)
            .ok_or_else(|| format!("unreadable local date {today_text}"))?;
        let report = cache.cached();
        Ok(space_view::growth(
            &points,
            span,
            today,
            &targets,
            report.as_deref(),
        ))
    })
    .await
}

/// Auto clean's state for Settings: the last run, the next one, and the safe targets
/// to tick. Never scans.
///
/// # Errors
///
/// Returns a message when no home folder is known or the task fails.
#[tauri::command]
pub async fn auto_clean_status(
    shared: State<'_, Arc<Shared>>,
    cache: State<'_, SpaceCache>,
) -> Result<space_view::AutoCleanStatus, String> {
    let settings = shared.config().app;
    let reclaim = settings.clone();
    let cache = cache.inner().clone();
    blocking(move || {
        let env = space_env(&reclaim)?;
        let targets = yardmaster_space::catalog(&env);
        let free = yardmaster_space::disk::disk_for(&env.home).map(|d| d.available);
        let last = crate::reclaim_schedule::last_run();
        let report = cache.cached();
        Ok(space_view::auto_status(
            &settings,
            last.as_ref(),
            &targets,
            report.as_deref(),
            free,
            now_ms(),
        ))
    })
    .await
}

/// One target's page: what it is, its items, and whether its owner is running now.
///
/// # Errors
///
/// Returns a message when the target is not on this machine or the task fails.
#[tauri::command]
pub async fn space_target(
    shared: State<'_, Arc<Shared>>,
    cache: State<'_, SpaceCache>,
    id: String,
) -> Result<TargetDetail, String> {
    let reclaim = shared.config().app;
    let cache = cache.inner().clone();
    blocking(move || {
        let env = space_env(&reclaim)?;
        let targets = yardmaster_space::catalog(&env);
        let report = view_report(&cache, &env, &targets, &reclaim);
        let owners = targets
            .iter()
            .find(|t| t.id == id)
            .map_or(&[][..], |t| t.owners);
        let busy = yardmaster_space::busy::Busy::scan();
        // Name the owner as the catalog does ("Android Studio"), not the kernel's
        // process name ("studio" or "qemu-system-aarch64").
        let running = owners
            .iter()
            .find(|o| busy.owner(&[**o]).is_some())
            .copied();
        space_view::target_detail(&report, &id, running, now_ms(), Some(env.home.as_path()))
            .ok_or_else(|| format!("{id} was not found on this disk"))
    })
    .await
}

/// The clean dry run: what `selection` would move to the Trash and what stays, kept so
/// `run_clean` moves exactly what was shown. `confirmed` are items the user chose to move
/// after the page warned they are in use (owner running, a process inside, a recent
/// write); auto clean and the CLI never take any.
///
/// # Errors
///
/// Returns a message when no home or Trash folder is known or the task fails.
#[tauri::command]
pub async fn preview_clean(
    shared: State<'_, Arc<Shared>>,
    pending: State<'_, PendingClean>,
    selection: yardmaster_space::Selection,
    confirmed: Option<Vec<yardmaster_space::Pick>>,
) -> Result<CleanPreview, String> {
    let reclaim = shared.config().app;
    let trash = trash()?;
    let plan_id = next_plan_id();
    let (plan, shown) = blocking(move || {
        let env = space_env(&reclaim)?;
        let targets = yardmaster_space::catalog(&env);
        let confirmed = confirmed.unwrap_or_default();
        let plan = yardmaster_space::plan_clean_confirmed(&targets, &env, &selection, &confirmed);
        let shown = space_view::clean_preview(&plan, plan_id, trash.bin(), Some(&env.home));
        Ok((plan, shown))
    })
    .await?;
    pending.store(plan_id, plan);
    Ok(shown)
}

/// Move the previewed items to the Trash (`clean_safely` checks each again).
///
/// # Errors
///
/// Returns a message when `plan_id` is not the latest preview or the task fails.
#[tauri::command]
pub async fn run_clean(
    app: AppHandle,
    shared: State<'_, Arc<Shared>>,
    pending: State<'_, PendingClean>,
    cache: State<'_, SpaceCache>,
    plan_id: u64,
) -> Result<space_view::CleanOutcome, String> {
    let plan = pending.take_or_stale(plan_id)?;
    let settings = shared.config().app;
    let home = space_env(&settings)?.home;
    let trash = trash()?;
    let cache_for_task = cache.inner().clone();
    let (report, before, disk) = blocking(move || {
        // Free space is read before and after so the result can say what the move
        // really gave back (nothing, until the Trash is emptied).
        let before = yardmaster_space::disk::disk_for(&home);
        let report = yardmaster_space::clean_safely(&plan, &trash);
        let disk = yardmaster_space::disk::disk_for(&home);
        if report.batch.is_some() {
            // The list drops what moved at once; patch + write last-scan.json off the
            // async thread.
            cache_for_task.patch(&report.moved, disk.as_ref());
        }
        Ok((report, before, disk))
    })
    .await?;
    if report.batch.is_some() {
        space_changed(&app, &cache, settings);
    }
    Ok(space_view::clean_outcome(
        &report,
        before.map(|d| d.available),
        disk.map(|d| d.available),
    ))
}

/// A byte count as the words every Reclaim number uses (`1.5 GB`), so the page never
/// formats sizes itself (the footer of a target page sums the picked items).
#[tauri::command]
#[must_use]
pub fn space_size_label(bytes: u64) -> String {
    crate::sessions::size_label(bytes)
}

/// A plan to reach `goal_bytes` of free space from the cached scan, safest items first
/// (see `space_view::make_room`). `unticked` are picks the user left out of the totals.
/// It reads and plans only; the picks go through `preview_clean` and `run_clean`.
///
/// # Errors
///
/// Returns a message when the goal is zero, no home folder or free space is known, or
/// the task fails.
#[tauri::command]
pub async fn space_make_room(
    shared: State<'_, Arc<Shared>>,
    cache: State<'_, SpaceCache>,
    goal_bytes: u64,
    unticked: Vec<yardmaster_space::Pick>,
) -> Result<space_view::MakeRoom, String> {
    if goal_bytes == 0 {
        return Err("Type how much free space you need.".to_owned());
    }
    let reclaim = shared.config().app;
    let cache = cache.inner().clone();
    blocking(move || {
        let env = space_env(&reclaim)?;
        let targets = yardmaster_space::catalog(&env);
        let report = view_report(&cache, &env, &targets, &reclaim);
        let free_now = yardmaster_space::disk::disk_for(&env.home)
            .or_else(|| report.disk.clone())
            .map(|d| d.available)
            .ok_or_else(|| "free space on this disk is not known".to_owned())?;
        Ok(space_view::make_room(
            &report,
            free_now,
            goal_bytes,
            &unticked,
            now_ms(),
        ))
    })
    .await
}

/// The dry run of an owner's cleanup command for `target` (`simulator-devices`,
/// `simulator-runtimes`, `pnpm-store`): its read-only listing and sizes, kept so `run_owner_command` runs
/// exactly what was shown. Only ever on a click; nothing runs it in the background.
///
/// # Errors
///
/// Returns a message when the target has no runnable command, no home folder is known,
/// the owner's binary is missing or running, or its listing fails.
#[tauri::command]
pub async fn preview_owner_command(
    pending: State<'_, PendingOwner>,
    target: String,
) -> Result<space_view::OwnerPreview, String> {
    let command = OwnerCommand::for_target(&target)
        .ok_or_else(|| "Yardmaster does not run that command; copy it instead".to_owned())?;
    let home = yardmaster_agents::paths::home().ok_or("no home folder known")?;
    let (plan, shown) = blocking(move || {
        let plan = yardmaster_agents::owner::plan_owner(command, &home)?;
        let shown = space_view::owner_preview(&plan, Some(&home));
        Ok((plan, shown))
    })
    .await?;
    pending.put(plan);
    Ok(shown)
}

/// Run the previewed owner command (`run_owner` checks the plan again first), then
/// drop the cached scan so the target page shows what is left. `chosen` names the
/// runtimes the user ticked (runtime delete only; the other commands take their whole
/// list).
///
/// # Errors
///
/// Returns a message when `plan_id` is not a kept preview or the task fails.
#[tauri::command]
pub async fn run_owner_command(
    app: AppHandle,
    shared: State<'_, Arc<Shared>>,
    pending: State<'_, PendingOwner>,
    cache: State<'_, SpaceCache>,
    plan_id: u64,
    chosen: Option<Vec<String>>,
) -> Result<space_view::OwnerResult, String> {
    let plan = pending
        .take(plan_id)
        .ok_or_else(|| crate::util::STALE_PREVIEW.to_owned())?;
    let home = yardmaster_agents::paths::home().ok_or("no home folder known")?;
    let command = plan.command();
    let (plan, outcome, disk) = blocking(move || {
        let outcome =
            yardmaster_agents::owner::run_owner(&plan, chosen.as_deref().unwrap_or(&[]), &home);
        let disk = yardmaster_space::disk::disk_for(&home);
        Ok((plan, outcome, disk))
    })
    .await?;
    if outcome.status == OwnerStatus::Refused {
        // Nothing ran: the same preview may run once the reason is gone (pnpm ends,
        // say); `run_owner` checks it in full again, its age included.
        pending.put_back(plan);
    } else {
        // Only its targets changed: those are measured again.
        cache.touch(
            command.touches().iter().map(|t| (*t).to_owned()),
            disk.as_ref(),
        );
        space_changed(&app, &cache, shared.config().app);
    }
    Ok(space_view::owner_result(command, &outcome))
}

/// What Yardmaster moved to the Trash (dev data and agent data), newest batch first.
///
/// # Errors
///
/// Returns a message when no Trash folder is known or the task fails.
#[tauri::command]
pub async fn trash_list(shared: State<'_, Arc<Shared>>) -> Result<TrashPayload, String> {
    let reclaim = shared.config().app;
    let trash = trash()?;
    blocking(move || {
        let env = space_env(&reclaim)?;
        let targets = yardmaster_space::catalog(&env);
        let name_of = |what: &str| {
            targets
                .iter()
                .find(|t| t.id == what)
                .map(|t| t.name.to_owned())
        };
        let (batches, notes) = trash.batches();
        Ok(space_view::trash_payload(
            &batches,
            notes,
            trash.bin(),
            &name_of,
            now_ms(),
            Some(&env.home),
        ))
    })
    .await
}

/// Put a batch (or one item of it) back where it came from; never overwrites.
///
/// # Errors
///
/// Returns a message when the batch is unknown, the journal is unreadable, or the task
/// fails.
#[tauri::command]
pub async fn restore_trash(
    app: AppHandle,
    shared: State<'_, Arc<Shared>>,
    cache: State<'_, SpaceCache>,
    batch: String,
    item: Option<u32>,
) -> Result<ReclaimResult, String> {
    let settings = shared.config().app;
    let home = space_env(&settings)?.home;
    let trash = trash()?;
    let (report, touched, disk) = blocking(move || {
        let touched = restored_targets(&trash.batches().0, &batch, item);
        let report = trash.restore(&batch, item).map_err(|e| e.to_string())?;
        Ok((report, touched, yardmaster_space::disk::disk_for(&home)))
    })
    .await?;
    if !report.restored.is_empty() {
        app.state::<SessionCache>().invalidate();
        crate::agent_data_map::invalidate();
        match touched {
            // Dev data came back: its targets are measured again.
            Some(targets) => {
                cache.touch(targets, disk.as_ref());
                space_changed(&app, &cache, settings);
            }
            // Agent data came back: no target names it, so everything is measured.
            None => reclaim_changed(&app, &cache),
        }
    }
    Ok(space_view::restore_result(&report))
}

/// The catalog targets a restore of `batch` (one `item` of it, or all) puts back;
/// `None` when any of it is agent data (`agent:<kind>`), which no target names.
fn restored_targets(
    batches: &[yardmaster_space::TrashBatch],
    batch: &str,
    item: Option<u32>,
) -> Option<Vec<String>> {
    let mut targets: Vec<String> = Vec::new();
    for it in batches
        .iter()
        .filter(|b| b.id == batch)
        .flat_map(|b| &b.items)
        .filter(|i| item.is_none_or(|n| n == i.item))
    {
        if it.what.starts_with("agent:") {
            return None;
        }
        if !targets.contains(&it.what) {
            targets.push(it.what.clone());
        }
    }
    Some(targets)
}

/// The configuration roots of this machine, for planning a change.
fn write_roots() -> Result<yardmaster_agents::ConfigRoots, String> {
    yardmaster_agents::ConfigRoots::detect().ok_or_else(|| "no home directory known".to_owned())
}

/// The dry run of copying an MCP server to other agents, each through its own `mcp add`
/// command. Writes nothing; keeps the plan so `apply_write` runs exactly what was shown.
///
/// # Errors
///
/// Returns a message when no agent has a server by that name, the name stands for
/// different servers, no home directory is known, or the task fails.
#[tauri::command]
pub async fn plan_mcp_copy(
    app: AppHandle,
    pending: State<'_, PendingWrite>,
    request: McpCopyRequest,
) -> Result<WritePreview, String> {
    let plan = blocking(move || {
        let roots = write_roots()?;
        // Project folders to read too: the working folder of each known session.
        let hints: Vec<std::path::PathBuf> = app
            .state::<SessionCache>()
            .get()
            .iter()
            .filter_map(|s| s.cwd.clone())
            .collect();
        let pick = yardmaster_agents::write::McpPick {
            name: request.name,
            agent: request.from,
        };
        yardmaster_agents::write::plan_mcp_copy(&roots, &hints, &pick, &request.to)
            .map_err(|e| e.to_string())
    })
    .await?;
    let plan_id = next_plan_id();
    let shown = write_view::preview(
        plan_id,
        &write_view::mcp_title(&plan.source().name),
        plan.steps(),
    );
    pending.store(plan_id, WritePlan::Mcp(Box::new(plan)));
    Ok(shown)
}

/// The dry run of linking skills into agents from `~/.agents/skills`, or (`unlink`) of
/// removing those links. Writes nothing; keeps the plan so `apply_write` runs exactly
/// what was shown.
///
/// # Errors
///
/// Returns a message when a skill is unknown, no home directory is known, or the task
/// fails.
#[tauri::command]
pub async fn plan_skill_links(
    pending: State<'_, PendingWrite>,
    request: SkillLinkRequest,
) -> Result<WritePreview, String> {
    let SkillLinkRequest {
        names,
        agents,
        unlink,
    } = request;
    let (plan, title) = blocking(move || {
        let roots = write_roots()?;
        let plan = if unlink {
            yardmaster_agents::write::plan_skill_unlinks(&roots, &names, &agents)
        } else {
            yardmaster_agents::write::plan_skill_links(&roots, &names, &agents)
        }
        .map_err(|e| e.to_string())?;
        let title = write_view::skills_title(unlink, &names, plan.steps());
        Ok((plan, title))
    })
    .await?;
    let plan_id = next_plan_id();
    let shown = write_view::preview(plan_id, &title, plan.steps());
    pending.store(plan_id, WritePlan::Skills(plan));
    Ok(shown)
}

/// The configuration roots and the inventory read from them, with the working folders
/// of the known sessions as project hints. Blocking: reads the agents' files.
fn config_inventory(
    app: &AppHandle,
) -> Result<
    (
        yardmaster_agents::ConfigRoots,
        yardmaster_agents::config::Inventory,
    ),
    String,
> {
    let roots = write_roots()?;
    let hints: Vec<std::path::PathBuf> = app
        .state::<SessionCache>()
        .get()
        .iter()
        .filter_map(|s| s.cwd.clone())
        .collect();
    let inv = yardmaster_agents::config::inventory(&roots, &hints);
    Ok((roots, inv))
}

/// Start each requested MCP server once, ask it for its tools, and stop it
/// (`yardmaster_agents::health`; at most 10 s each, a few at a time). Runs only when the
/// user clicks Check. Nothing is written; no environment value is part of the result.
///
/// # Errors
///
/// Returns a message when no home directory is known or the task fails.
#[tauri::command]
pub async fn check_mcp_servers(
    app: AppHandle,
    request: HealthRequest,
) -> Result<HealthPayload, String> {
    blocking(move || {
        let (roots, inv) = config_inventory(&app)?;
        let home = yardmaster_agents::paths::home();
        let picks = health_view::select(&inv, &request.identities);
        let to_check: Vec<&yardmaster_agents::config::McpServer> = picks
            .iter()
            .filter_map(|(_, pick)| match pick {
                Pick::Check(server) => Some(*server),
                Pick::Disabled(_) => None,
            })
            .collect();
        let opts = yardmaster_agents::health::CheckOptions::new(roots.home.clone());
        let mut checks = yardmaster_agents::health::check_servers(&to_check, &opts).into_iter();
        let rows = picks
            .iter()
            .filter_map(|(identity, pick)| match pick {
                Pick::Check(_) => checks
                    .next()
                    .map(|c| health_view::row(identity, &c, home.as_deref())),
                Pick::Disabled(server) => {
                    Some(health_view::disabled_row(identity, server, home.as_deref()))
                }
            })
            .collect();
        Ok(HealthPayload { rows })
    })
    .await
}

/// The dry run of installing a skill from GitHub into `~/.agents/skills`: the source is
/// cloned once (git, HTTPS, github.com only) into a scratch folder that is deleted again;
/// nothing from the skill runs. Keeps the plan so `apply_write` writes exactly what was
/// shown.
///
/// # Errors
///
/// Returns a message when the source cannot be parsed, git is missing or the clone
/// fails, the repository has no single skill, no home directory is known, or the task
/// fails.
#[tauri::command]
pub async fn plan_skill_install(
    pending: State<'_, PendingWrite>,
    request: SkillInstallRequest,
) -> Result<WritePreview, String> {
    let plan = blocking(move || {
        let roots = write_roots()?;
        yardmaster_agents::write::plan_skill_install(&roots, request.spec.trim())
            .map_err(|e| e.to_string())
    })
    .await?;
    let plan_id = next_plan_id();
    let shown = write_view::skill_install_preview(
        plan_id,
        &plan,
        yardmaster_agents::paths::home().as_deref(),
    );
    pending.store(plan_id, WritePlan::SkillInstall(Box::new(plan)));
    Ok(shown)
}

/// Skills to check or update, by folder name in `~/.agents/skills`.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct SkillNamesRequest {
    /// Folder names; every skill with a known source when empty.
    #[serde(default)]
    pub names: Vec<String>,
}

/// Every installed skill whose GitHub source Yardmaster or the `skills` CLI recorded,
/// read from disk only (no network).
///
/// # Errors
///
/// Returns a message when there is no home folder or the task fails.
#[tauri::command]
pub async fn skill_sources() -> Result<Vec<write_view::SkillSourceView>, String> {
    blocking(move || {
        let roots = write_roots()?;
        let data = yardmaster_core::config::data_dir();
        let origins = yardmaster_agents::write::skill_origins(&roots, data.as_deref());
        Ok(write_view::skill_sources(origins.into_values()))
    })
    .await
}

/// Ask GitHub whether the sources of these skills have a newer version (one
/// `git clone --depth 1 --filter=blob:none` per repository). Runs only on a click.
///
/// # Errors
///
/// Returns a message when there is no home folder or the task fails.
#[tauri::command]
pub async fn check_skill_updates(
    request: SkillNamesRequest,
) -> Result<Vec<write_view::SkillUpdateRow>, String> {
    blocking(move || {
        let roots = write_roots()?;
        let data = yardmaster_core::config::data_dir();
        let checks =
            yardmaster_agents::write::check_skill_updates(&roots, data.as_deref(), &request.names);
        Ok(write_view::skill_update_rows(&checks))
    })
    .await
}

/// The dry run of updating one skill from its recorded GitHub source.
///
/// # Errors
///
/// Returns a message when no source is recorded, the fetch fails, there is no data
/// folder for the backup, or the task fails.
#[tauri::command]
pub async fn plan_skill_update(
    pending: State<'_, PendingWrite>,
    request: SkillInstallRequest,
) -> Result<WritePreview, String> {
    let data = yardmaster_core::config::data_dir()
        .ok_or_else(|| "no data folder for the backup".to_owned())?;
    let for_plan = data.clone();
    let plan = blocking(move || {
        let roots = write_roots()?;
        yardmaster_agents::write::plan_skill_update(&roots, Some(&for_plan), request.spec.trim())
            .map_err(|e| e.to_string())
    })
    .await?;
    let plan_id = next_plan_id();
    let backups = yardmaster_agents::write::skill_backup_dir().unwrap_or_else(|| data.clone());
    let shown = write_view::skill_update_preview(
        plan_id,
        &plan,
        &backups,
        yardmaster_agents::paths::home().as_deref(),
    );
    pending.store(
        plan_id,
        WritePlan::SkillUpdate {
            plan: Box::new(plan),
            data,
        },
    );
    Ok(shown)
}

/// The dry run of updating several skills from their recorded GitHub sources (one
/// clone per repository).
///
/// # Errors
///
/// Returns a message when `git` is missing, there is no home or data folder, or the
/// task fails.
#[tauri::command]
pub async fn plan_skill_updates(
    pending: State<'_, PendingWrite>,
    request: SkillNamesRequest,
) -> Result<WritePreview, String> {
    let data = yardmaster_core::config::data_dir()
        .ok_or_else(|| "no data folder for the backup".to_owned())?;
    let for_plan = data.clone();
    let plan = blocking(move || {
        let roots = write_roots()?;
        yardmaster_agents::write::plan_skill_updates(&roots, Some(&for_plan), &request.names)
            .map_err(|e| e.to_string())
    })
    .await?;
    let plan_id = next_plan_id();
    let backups = yardmaster_agents::write::skill_backup_dir().unwrap_or_else(|| data.clone());
    let shown = write_view::skill_updates_preview(
        plan_id,
        &plan,
        &backups,
        yardmaster_agents::paths::home().as_deref(),
    );
    pending.store(
        plan_id,
        WritePlan::SkillUpdates {
            plan: Box::new(plan),
            data,
        },
    );
    Ok(shown)
}

/// The text of a rule file Yardmaster can edit (`CLAUDE.md`, `AGENTS.md`, `GEMINI.md`
/// the inventory found), for the editor to start from.
///
/// # Errors
///
/// Returns a message when the path is not such a file, is a link, is over 1 MiB, or is
/// not UTF-8 text, or when the task fails.
#[tauri::command]
pub async fn read_rule_file(
    app: AppHandle,
    request: RulePathRequest,
) -> Result<RuleDocument, String> {
    blocking(move || {
        let (_, inv) = config_inventory(&app)?;
        let text =
            yardmaster_agents::write::read_rule(&inv, &request.path).map_err(|e| e.to_string())?;
        let file = inv.rules.iter().find(|f| f.path == request.path);
        let home = yardmaster_agents::paths::home();
        Ok(write_view::rule_document(
            &request.path,
            file.map_or("", |f| f.kind.label()),
            file.map_or(&[][..], |f| f.readers.as_slice()),
            text,
            home.as_deref(),
        ))
    })
    .await
}

/// The dry run of replacing a rule file's text: a line diff. Writes nothing; keeps the
/// plan so `apply_write` runs exactly what was shown (after copying the current file to
/// the backup folder).
///
/// # Errors
///
/// Returns a message when the path is not an editable rule file, the new text is over
/// 1 MiB or has a NUL character, no backup folder is known, or the task fails.
#[tauri::command]
pub async fn plan_rule_edit(
    app: AppHandle,
    pending: State<'_, PendingWrite>,
    request: RuleEditRequest,
) -> Result<WritePreview, String> {
    let (plan, backups) = blocking(move || {
        let backups = rule_backups()?;
        let (_, inv) = config_inventory(&app)?;
        let plan = yardmaster_agents::write::plan_rule_edit(&inv, &request.path, &request.text)
            .map_err(|e| e.to_string())?;
        Ok((plan, backups))
    })
    .await?;
    Ok(keep_rule_plan(&pending, plan, backups, None))
}

/// The dry run of one permission change (Claude Code's `permissions.allow/ask/deny/
/// defaultMode`, Codex's `approval_policy` / `sandbox_mode`) in a settings file the
/// configuration inventory found. Writes nothing; keeps the plan so `apply_write` runs
/// exactly what was shown.
///
/// # Errors
///
/// Returns a message when the file is not an editable settings file, the setting or a
/// value is not one Yardmaster writes, no backup folder is known, or the task fails.
#[tauri::command]
pub async fn plan_permission_edit(
    app: AppHandle,
    pending: State<'_, PendingWrite>,
    request: yardmaster_agents::write::PermissionEdit,
) -> Result<WritePreview, String> {
    let agent = request.agent.clone();
    let (plan, backups) = blocking(move || {
        let backups = rule_backups()?;
        let (_, inv) = config_inventory(&app)?;
        let plan = yardmaster_agents::write::plan_permission_edit(&inv, &request)
            .map_err(|e| e.to_string())?;
        Ok((plan, backups))
    })
    .await?;
    let plan_id = next_plan_id();
    let shown = write_view::permission_preview(
        plan_id,
        &agent,
        &plan,
        &backups,
        yardmaster_agents::paths::home().as_deref(),
    );
    pending.store(
        plan_id,
        WritePlan::Permission {
            plan: Box::new(plan),
            backups,
        },
    );
    Ok(shown)
}

/// The dry run of the drift fix: the file (`CLAUDE.md` or `GEMINI.md`) becomes one
/// import of the `AGENTS.md` next to it. Writes nothing; keeps the plan so `apply_write`
/// runs exactly what was shown.
///
/// # Errors
///
/// Returns a message when the path is not the first file of a drift pair that differs or
/// is identical, Gemini CLI could not reach the `AGENTS.md`, no backup folder is known,
/// or the task fails.
#[tauri::command]
pub async fn plan_drift_fix(
    app: AppHandle,
    pending: State<'_, PendingWrite>,
    request: RulePathRequest,
) -> Result<WritePreview, String> {
    let (plan, backups) = blocking(move || {
        let backups = rule_backups()?;
        let (_, inv) = config_inventory(&app)?;
        let plan = yardmaster_agents::write::plan_drift_fix(&inv, &request.path)
            .map_err(|e| e.to_string())?;
        Ok((plan, backups))
    })
    .await?;
    Ok(keep_rule_plan(&pending, plan, backups, None))
}

/// Where rule backups go; a change is not planned without one.
fn rule_backups() -> Result<std::path::PathBuf, String> {
    yardmaster_agents::write::rule_backup_dir()
        .ok_or_else(|| "no data folder known for the backup of the current file".to_owned())
}

/// The backups Yardmaster took of one rule file (read-only): time, size, and what
/// restoring each would change against the file now.
///
/// # Errors
///
/// Returns a message when the path is not an editable rule file, no backup folder is
/// known, the folder cannot be read, or the task fails.
#[tauri::command]
pub async fn list_rule_backups(
    app: AppHandle,
    request: RulePathRequest,
) -> Result<RuleBackupsPayload, String> {
    blocking(move || {
        let backups = rule_backups()?;
        let (_, inv) = config_inventory(&app)?;
        let rows =
            yardmaster_agents::write::rules::list_rule_backups(&inv, &request.path, &backups)
                .map_err(|e| e.to_string())?;
        let home = yardmaster_agents::paths::home();
        Ok(write_view::rule_backups_payload(
            &request.path,
            &rows,
            &backups,
            home.as_deref(),
        ))
    })
    .await
}

/// The dry run of restoring a rule file from one of its backups. It is an ordinary
/// edit (`plan_rule_edit` with the backup's text): a line diff now, and on apply a
/// backup of the current text, an atomic rename, and a read-back. Writes nothing.
///
/// # Errors
///
/// Returns a message when the path is not an editable rule file, the name is not one
/// of its backups, the backup cannot be read as text, no backup folder is known, or
/// the task fails.
#[tauri::command]
pub async fn plan_rule_restore(
    app: AppHandle,
    pending: State<'_, PendingWrite>,
    request: RuleRestoreRequest,
) -> Result<WritePreview, String> {
    let (plan, backups, taken) = blocking(move || {
        let backups = rule_backups()?;
        let (_, inv) = config_inventory(&app)?;
        let text = yardmaster_agents::write::rules::read_rule_backup(
            &inv,
            &request.path,
            &backups,
            &request.backup,
        )
        .map_err(|e| e.to_string())?;
        let plan = yardmaster_agents::write::plan_rule_edit(&inv, &request.path, &text)
            .map_err(|e| e.to_string())?;
        // `read_rule_backup` accepted the name, so it starts with the time.
        let taken = request
            .backup
            .split_once('-')
            .and_then(|(ms, _)| ms.parse::<u64>().ok())
            .unwrap_or(0);
        Ok((plan, backups, taken))
    })
    .await?;
    Ok(keep_rule_plan(&pending, plan, backups, Some(taken)))
}

/// Label a rule plan and keep it as the pending one; `restored_from` is the time of
/// the backup a restore takes its text from.
fn keep_rule_plan(
    pending: &PendingWrite,
    plan: yardmaster_agents::write::RuleEditPlan,
    backups: std::path::PathBuf,
    restored_from: Option<u64>,
) -> WritePreview {
    let plan_id = next_plan_id();
    let home = yardmaster_agents::paths::home();
    let shown = match restored_from {
        Some(taken) => {
            write_view::rule_restore_preview(plan_id, &plan, &backups, home.as_deref(), taken)
        }
        None => write_view::rule_preview(plan_id, &plan, &backups, home.as_deref()),
    };
    pending.store(
        plan_id,
        WritePlan::Rule {
            plan: Box::new(plan),
            backups,
        },
    );
    shown
}

/// Apply the previewed change (each step is checked against the disk again, performed,
/// and verified). A preview applies once.
///
/// # Errors
///
/// Returns a message when `plan_id` is not the latest preview or the task fails.
#[tauri::command]
pub async fn apply_write(
    shared: SharedState<'_>,
    pending: State<'_, PendingWrite>,
    plan_id: u64,
) -> Result<WriteResult, String> {
    let plan = pending.take_or_stale(plan_id)?;
    let is_statusline = matches!(plan, WritePlan::StatusLine { .. });
    let report = blocking(move || Ok(plan.apply())).await?;
    if is_statusline {
        shared.limits_changed();
    }
    Ok(write_view::result(&report))
}

/// One skill in full for the Config → Skills detail panel: its `SKILL.md`, front matter,
/// files, estimated size in tokens, who loads it, and its spec problems. Read-only.
///
/// # Errors
///
/// Returns a message when no skill has that name, its `SKILL.md` cannot be read, no home
/// directory is known, or the task fails.
#[tauri::command]
pub async fn get_skill_detail(
    app: AppHandle,
    request: crate::skill_view::SkillDetailRequest,
) -> Result<crate::skill_view::SkillDetail, String> {
    blocking(move || {
        let sessions = app.state::<SessionCache>().get();
        let inv = yardmaster_agents::inventory_for(&sessions)
            .ok_or_else(|| "no home directory known".to_owned())?;
        let home = yardmaster_agents::paths::home();
        crate::skill_view::detail(&inv, &request.name, home.as_deref())
    })
    .await
}

/// Search for skill repositories while the user types in "Add a skill": one
/// unauthenticated request to `api.github.com` (`yardmaster_agents::skill_search`), sent
/// only for the text typed there, never in the background. Picking a result only fills
/// the install field; installing stays `plan_skill_install` and its preview.
///
/// # Errors
///
/// Returns a sentence when the service cannot be reached, its search limit is reached, or
/// the task fails.
#[tauri::command]
pub async fn search_skill_repos(
    query: String,
) -> Result<Vec<yardmaster_agents::skill_search::SkillRepo>, String> {
    blocking(move || yardmaster_agents::skill_search::search_skills(&query)).await
}
