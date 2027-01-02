//! Background poll loop.
//!
//! One thread owns one [`Discovery`] for the lifetime of the app (CPU percentages are a
//! delta between two refreshes, so the engine must persist). It scans on a cadence that
//! depends on whether the popover is visible, backs off while nothing changes, and emits
//! only diffs to the WebView. Each tick also scans the live agent sessions
//! (`yardmaster-agents::LiveScanner`) and emits them when their signature changes. The same
//! thread decides which changes deserve a desktop notification.
//!
//! Cadence ideas: foreground/background intervals and sliced sleeps so a tray click takes
//! effect at once (`portsy`, ideas only), adaptive backoff after unchanged ticks
//! (`port-killer`, MIT), first-scan suppression (`portiye`, MIT).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use sysinfo::Networks;
use tauri::{AppHandle, Emitter, Rect};
use tauri_plugin_notification::NotificationExt;
use yardmaster_agents::{AgentLimits, LiveScanner};
use yardmaster_core::{Agent, Config, Discovery, MenuModule, PortEntry, Snapshot};

use crate::agents_view::{self, AgentsPayload};
use crate::claude_fetch::ClaudeFetch;
use crate::tray;
use crate::usage_view::{self, Limits};
use crate::vendor_fetch::VendorFetch;
use crate::view::{self, Diff, PortRow, RowKey, SnapshotPayload};

/// Event carrying a full row list.
pub const EVENT_SNAPSHOT: &str = "ports://snapshot";
/// Event carrying a [`Diff`].
pub const EVENT_CHANGED: &str = "ports://changed";
/// Event carrying an error message when a scan failed.
pub const EVENT_ERROR: &str = "ports://error";
/// Event carrying the full [`AgentsPayload`] whenever live sessions change.
pub const EVENT_AGENTS: &str = "agents://snapshot";
/// Event carrying the full [`ConfigPayload`] after any change.
pub const EVENT_CONFIG: &str = "config://changed";
/// Event carrying every tool's plan limits ([`Shared::limits`]) after each reading and
/// whenever the running agents change.
pub const EVENT_LIMITS: &str = "limits://snapshot";

/// Poll interval while the popover is visible.
pub const VISIBLE_INTERVAL: Duration = Duration::from_secs(2);
/// Poll interval while the popover is hidden.
pub const HIDDEN_INTERVAL: Duration = Duration::from_secs(10);
/// Upper bound after backoff.
pub const MAX_INTERVAL: Duration = Duration::from_secs(30);
/// Sleep granularity; mode changes and rescan requests are noticed within one slice.
const SLICE: Duration = Duration::from_millis(100);
/// Never fire more than this many notifications per tick (a burst of ports from one
/// `docker compose up` becomes a single summary).
const MAX_NOTIFICATIONS_PER_TICK: usize = 3;
/// How often the Codex rate-limit reading is refreshed.
const QUOTA_INTERVAL: Duration = Duration::from_secs(60);
/// A window at or past this share of its limit turns the tray glyph to attention.
const QUOTA_HOT_PERCENT: f64 = 95.0;
/// How often "tokens today" is recounted while the menu bar shows it (a full session
/// scan, so on its own thread and not every tick).
const TOKENS_INTERVAL: Duration = Duration::from_secs(300);
/// How often that thread checks whether the menu bar asks for the count at all.
const TOKENS_CHECK: Duration = Duration::from_secs(15);

/// Config plus where it lives and whether loading it failed.
#[derive(Debug, Clone, Serialize)]
pub struct ConfigPayload {
    /// Current config (defaults when the file is missing or broken).
    pub config: Config,
    /// File path, when a config directory is known.
    pub path: Option<String>,
    /// Why the last change could not be saved.
    pub error: Option<String>,
    /// Set when the file could not be read at start, so the defaults are in use.
    pub unread: Option<UnreadConfig>,
}

/// A config file that could not be read when the app started.
#[derive(Debug, Clone, Serialize)]
pub struct UnreadConfig {
    /// Why it could not be read.
    pub error: String,
    /// Where it was moved before the first save, `None` until then.
    pub kept_at: Option<String>,
    /// Whether the file still has to be moved before anything is saved.
    #[serde(skip)]
    in_place: bool,
}

/// State shared between the poll thread, the tray, and IPC commands.
#[derive(Debug)]
pub struct Shared {
    rows: Mutex<Vec<PortRow>>,
    agents: Mutex<AgentsPayload>,
    taken_at_ms: AtomicU64,
    visible: AtomicBool,
    dashboard_open: AtomicBool,
    scan_now: AtomicBool,
    full_next: AtomicBool,
    pinned: AtomicBool,
    config: Mutex<Config>,
    /// Serialises config disk saves while keeping `config` unlocked during file I/O.
    save_lock: Mutex<()>,
    config_error: Mutex<Option<String>>,
    config_unread: Mutex<Option<UnreadConfig>>,
    last_anchor: Mutex<Option<Rect>>,
    quota: Mutex<Vec<AgentLimits>>,
    tokens_today: Mutex<Option<u64>>,
    claude_fetch: ClaudeFetch,
    vendor_fetch: VendorFetch,
    limits_dirty: AtomicBool,
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

impl Shared {
    /// Empty state; nothing scanned yet. Loads the config file (defaults on error, with
    /// the error kept for the UI).
    #[must_use]
    pub fn new() -> Self {
        let (config, config_unread) = match Config::load() {
            Ok(c) => (c, None),
            Err(e) => (
                Config::default(),
                Some(UnreadConfig {
                    error: e.to_string(),
                    kept_at: None,
                    in_place: true,
                }),
            ),
        };
        Self {
            rows: Mutex::new(Vec::new()),
            agents: Mutex::new(AgentsPayload::default()),
            taken_at_ms: AtomicU64::new(0),
            visible: AtomicBool::new(false),
            dashboard_open: AtomicBool::new(false),
            scan_now: AtomicBool::new(false),
            full_next: AtomicBool::new(true),
            pinned: AtomicBool::new(false),
            config: Mutex::new(config),
            save_lock: Mutex::new(()),
            config_error: Mutex::new(None),
            config_unread: Mutex::new(config_unread),
            last_anchor: Mutex::new(None),
            quota: Mutex::new(Vec::new()),
            tokens_today: Mutex::new(None),
            claude_fetch: ClaudeFetch::default(),
            vendor_fetch: VendorFetch::default(),
            limits_dirty: AtomicBool::new(false),
        }
    }

    /// Latest rows.
    pub fn rows(&self) -> Vec<PortRow> {
        self.rows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Latest live agent sessions.
    pub fn agents(&self) -> AgentsPayload {
        self.agents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Latest plan-limit reading of each tool that keeps one (Claude Code through the
    /// relay, Codex from its rollouts).
    pub fn quota(&self) -> Vec<AgentLimits> {
        self.quota
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Plan limits as the popover and the tray menu list them: Claude Code and Codex
    /// always, then every other running agent, each with its reading or why there is none.
    pub fn limits(&self) -> Vec<Limits> {
        let running: Vec<Agent> = self
            .agents()
            .rows
            .iter()
            .map(|r| r.live.agent.clone())
            .collect();
        let config = self.config();
        let rows = usage_view::live_limits(
            &self.quota(),
            &running,
            now_ms(),
            usage_view::Display::of(&config.app),
            Some(&self.claude_fetch.status()),
            Some(&self.vendor_fetch.status()),
        );
        // The user's order; hidden tools stay in so the UI can offer to show them.
        let rows = usage_view::order_limits(rows, &config.app.limits_order);
        // Hidden bars leave the tray menu too; the card keeps a line to show them.
        usage_view::arrange_windows(
            rows,
            &config.app.limits_windows_order,
            &config.app.limits_windows_hidden,
        )
    }

    /// The Claude limits worker's wake-up and status.
    pub fn claude_fetch(&self) -> &ClaudeFetch {
        &self.claude_fetch
    }

    /// The Cursor and Codex reset-credits worker's wake-up and status.
    pub fn vendor_fetch(&self) -> &VendorFetch {
        &self.vendor_fetch
    }

    /// Re-read the limits and emit them on the next tick (a fetch finished or started).
    pub fn limits_changed(&self) {
        self.limits_dirty.store(true, Ordering::Relaxed);
        self.request_scan();
    }

    fn set_quota(&self, limits: Vec<AgentLimits>) {
        *self.quota.lock().unwrap_or_else(PoisonError::into_inner) = limits;
    }

    /// Tokens every agent used since local midnight, as last counted; `None` until the
    /// menu bar first asks for it.
    pub fn tokens_today(&self) -> Option<u64> {
        *self
            .tokens_today
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn set_tokens_today(&self, tokens: u64) {
        *self
            .tokens_today
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(tokens);
    }

    fn set_agents(&self, agents: AgentsPayload) {
        *self.agents.lock().unwrap_or_else(PoisonError::into_inner) = agents;
    }

    /// Latest snapshot as an event payload.
    pub fn snapshot(&self) -> SnapshotPayload {
        SnapshotPayload {
            taken_at_ms: self.taken_at_ms.load(Ordering::Relaxed),
            rows: self.rows(),
        }
    }

    /// Entry for a key, if it is still in the latest snapshot.
    pub fn find(&self, key: RowKey) -> Option<PortEntry> {
        self.rows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|r| r.key == key)
            .map(|r| r.entry.clone())
    }

    /// Full row for a key, if it is still in the latest snapshot.
    pub fn find_row(&self, key: RowKey) -> Option<PortRow> {
        self.rows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|r| r.key == key)
            .cloned()
    }

    /// Ask the loop to scan on its next slice.
    pub fn request_scan(&self) {
        self.scan_now.store(true, Ordering::Relaxed);
    }

    /// Ask the loop to scan and emit a full snapshot (used after config changes).
    pub fn request_full_scan(&self) {
        self.full_next.store(true, Ordering::Relaxed);
        self.request_scan();
    }

    /// Record whether the popover is visible; showing it triggers an immediate full scan.
    pub fn set_visible(&self, visible: bool) {
        let was = self.visible.swap(visible, Ordering::Relaxed);
        if visible && !was {
            self.request_full_scan();
            self.opened();
        }
    }

    /// The user opened the popover or the main window. Under the "On click" Keychain
    /// setting this counts as a click: a limits fetch that waits on the Keychain runs
    /// now, while they are looking (macOS may ask), never in the background.
    pub fn opened(&self) {
        self.claude_fetch().request_if_waiting();
        self.vendor_fetch().request_if_waiting();
    }

    /// Whether the popover is visible.
    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::Relaxed)
    }

    /// Record whether the main window exists; opening it triggers a full scan.
    pub fn set_dashboard_open(&self, open: bool) {
        let was = self.dashboard_open.swap(open, Ordering::Relaxed);
        if open && !was {
            self.request_full_scan();
        }
    }

    /// Whether someone is looking: the popover is visible or the main window is open.
    /// Drives the poll cadence; notifications still key off the popover alone.
    pub fn is_watched(&self) -> bool {
        self.is_visible() || self.dashboard_open.load(Ordering::Relaxed)
    }

    /// Keep the popover open when it loses focus.
    pub fn set_pinned(&self, pinned: bool) {
        self.pinned.store(pinned, Ordering::Relaxed);
    }

    /// Whether the popover stays open on blur.
    pub fn is_pinned(&self) -> bool {
        self.pinned.load(Ordering::Relaxed)
    }

    /// Copy of the current config.
    pub fn config(&self) -> Config {
        self.config
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Config plus path and load error, for the UI.
    pub fn config_payload(&self) -> ConfigPayload {
        ConfigPayload {
            config: self.config(),
            path: yardmaster_core::config::config_path().map(|p| p.display().to_string()),
            error: self
                .config_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            unread: self.config_unread(),
        }
    }

    fn config_unread(&self) -> Option<UnreadConfig> {
        self.config_unread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Save `config`. A file that could not be read at start is moved out of the way
    /// first; when that fails, nothing is saved. Call with `save_lock` held.
    fn save_config(&self, config: &Config) -> Result<(), String> {
        if let Some(unread) = self.config_unread().filter(|u| u.in_place) {
            let kept = match yardmaster_core::config::config_path() {
                Some(path) => Config::set_aside(&path).map_err(|e| e.to_string())?,
                None => None,
            };
            *self
                .config_unread
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(UnreadConfig {
                kept_at: kept.map(|p| p.display().to_string()),
                in_place: false,
                ..unread
            });
        }
        config.save().map_err(|e| e.to_string())
    }

    /// Mutate the config, persist it, and re-derive rows. Returns the closure's value.
    ///
    /// # Errors
    ///
    /// Returns the save error message; the in-memory change is kept so the UI stays
    /// consistent and the error is surfaced in the config payload.
    pub fn update_config<T>(
        &self,
        app: &AppHandle,
        f: impl FnOnce(&mut Config) -> T,
    ) -> Result<T, String> {
        self.try_update_config(app, |c| Ok::<T, std::convert::Infallible>(f(c)))
    }

    /// Try to mutate the config; if `f` returns `Err`, aborts immediately without saving,
    /// rescanning, or emitting `config://changed`. Otherwise persists the updated config
    /// with `self.config` unlocked during disk I/O (serialised by `save_lock`).
    ///
    /// # Errors
    ///
    /// Returns `f`'s error when it rejects the change, or the save error message when
    /// persisting fails (the in-memory change is kept and surfaced in the config payload).
    pub fn try_update_config<T, E: std::fmt::Display>(
        &self,
        app: &AppHandle,
        f: impl FnOnce(&mut Config) -> Result<T, E>,
    ) -> Result<T, String> {
        let (out, error) = self.try_apply_config(f, |cfg| self.save_config(cfg))?;
        self.request_full_scan();
        emit(app, EVENT_CONFIG, &self.config_payload());
        match error {
            Some(e) => Err(e),
            None => Ok(out),
        }
    }

    fn try_apply_config<T, E: std::fmt::Display>(
        &self,
        f: impl FnOnce(&mut Config) -> Result<T, E>,
        save: impl FnOnce(&Config) -> Result<(), String>,
    ) -> Result<(T, Option<String>), String> {
        let _save_guard = self
            .save_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (out, snapshot) = {
            let mut config = self.config.lock().unwrap_or_else(PoisonError::into_inner);
            let out = f(&mut config).map_err(|e| e.to_string())?;
            (out, config.clone())
        };
        let error = save(&snapshot).err();
        error.clone_into(
            &mut self
                .config_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        Ok((out, error))
    }

    /// Remember where the tray icon was last clicked so the shortcut can reuse it.
    pub fn set_anchor(&self, rect: Rect) {
        *self
            .last_anchor
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(rect);
    }

    /// Last known tray icon rect.
    pub fn anchor(&self) -> Option<Rect> {
        *self
            .last_anchor
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn replace(&self, rows: Vec<PortRow>, taken_at_ms: u64) {
        *self.rows.lock().unwrap_or_else(PoisonError::into_inner) = rows;
        self.taken_at_ms.store(taken_at_ms, Ordering::Relaxed);
    }
}

/// Interval for the next sleep given visibility and how many ticks saw no change.
#[must_use]
pub fn interval(visible: bool, unchanged_ticks: u32) -> Duration {
    let base = if visible {
        VISIBLE_INTERVAL
    } else {
        HIDDEN_INTERVAL
    };
    let scaled = match unchanged_ticks {
        0..=5 => base,
        6..=11 => base.mul_f32(1.5),
        _ => base * 2,
    };
    scaled.min(MAX_INTERVAL)
}

#[derive(Debug, Clone, Serialize)]
struct ErrorPayload {
    message: String,
}

/// Start the poll thread. Returns immediately.
pub fn spawn(app: AppHandle, shared: Arc<Shared>) {
    let tokens_shared = Arc::clone(&shared);
    let builder = thread::Builder::new().name("yardmaster-poller".into());
    let spawned = builder.spawn(move || run(&app, &shared));
    if let Err(e) = spawned {
        eprintln!("yardmaster: could not start poll thread: {e}");
    }
    let builder = thread::Builder::new().name("yardmaster-tokens-today".into());
    if let Err(e) = builder.spawn(move || count_tokens(&tokens_shared)) {
        eprintln!("yardmaster: could not start the token counter: {e}");
    }
}

/// Recount "tokens today" every [`TOKENS_INTERVAL`] while a menu-bar slot shows it; the
/// poll thread picks the number up on its next tick. Reads session files only.
fn count_tokens(shared: &Shared) {
    let mut last: Option<Instant> = None;
    loop {
        let wanted = shared
            .config()
            .app
            .menu_bar()
            .iter()
            .any(|s| s.module == MenuModule::Tokens);
        if wanted && last.is_none_or(|t| t.elapsed() >= TOKENS_INTERVAL) {
            last = Some(Instant::now());
            let sessions =
                crate::usage_view::recorded(&yardmaster_agents::scan_all().sessions, now_ms());
            let report = yardmaster_agents::usage(
                &sessions,
                &yardmaster_agents::UsageOptions {
                    days: 1,
                    ..yardmaster_agents::UsageOptions::default()
                },
            );
            shared.set_tokens_today(report.total.total());
            shared.request_scan();
        }
        thread::sleep(TOKENS_CHECK);
    }
}

/// Scan the live agent sessions, carry today's ended ones over, and store the result.
/// Returns the previous payload (for notifications), the new one, and whether it changed.
fn scan_agents(
    live: &mut LiveScanner,
    snapshot: &Snapshot,
    home: Option<&std::path::Path>,
    shared: &Shared,
    signature: &mut Option<u64>,
) -> (AgentsPayload, AgentsPayload, bool) {
    let mut agents = agents_view::payload(&live.scan(Some(snapshot)), home);
    let prev = shared.agents();
    let now = now_ms();
    agents.ended = agents_view::merge_ended(
        &prev.ended,
        agents_view::ended_between(&prev.rows, &agents.rows, now),
        now,
    );
    let next = agents_view::signature(&agents);
    let changed = *signature != Some(next);
    *signature = Some(next);
    shared.set_agents(agents.clone());
    (prev, agents, changed)
}

fn emit_error(app: &AppHandle, error: &impl std::fmt::Display) {
    let message = error.to_string();
    emit(app, EVENT_ERROR, &ErrorPayload { message });
}

fn run(app: &AppHandle, shared: &Shared) {
    let mut discovery = Discovery::new();
    let mut networks = Networks::new();
    let mut unchanged: u32 = 0;
    let mut first = true;
    let mut tick: u32 = 0;
    let mut lan_ip = None;
    let mut live = LiveScanner::new();
    let home = yardmaster_agents::paths::home();
    let mut agents_signature: Option<u64> = None;
    let mut quota_poll = QuotaPoll::new();

    loop {
        match discovery.snapshot() {
            Ok(snapshot) => {
                // Interface addresses change rarely; refresh every 6th tick.
                if tick % 6 == 0 {
                    lan_ip = lan_address(&mut networks);
                }
                tick = tick.wrapping_add(1);
                let config = shared.config();
                let next = view::rows(&snapshot, &config, lan_ip);
                let prev = shared.rows();
                let diff = view::diff(&prev, &next);
                shared.replace(next, snapshot.taken_at_ms);
                let full = shared.full_next.swap(false, Ordering::Relaxed);

                if full {
                    emit(app, EVENT_SNAPSHOT, &shared.snapshot());
                    unchanged = 0;
                } else if diff.is_empty() {
                    unchanged = unchanged.saturating_add(1);
                } else {
                    emit(app, EVENT_CHANGED, &diff);
                    unchanged = 0;
                }
                live.set_protected(config.protected.clone());
                let (prev_agents, agents, agents_changed) = scan_agents(
                    &mut live,
                    &snapshot,
                    home.as_deref(),
                    shared,
                    &mut agents_signature,
                );
                if full || agents_changed {
                    emit(app, EVENT_AGENTS, &agents);
                }
                if agents_changed {
                    unchanged = 0;
                }

                // A full scan (popover shown, Rescan, config saved) reads the limits again.
                let (quota_notices, quota_read) =
                    quota_poll.read(shared, config.app.notify_quota, full);
                if full || quota_read || agents_changed {
                    emit(app, EVENT_LIMITS, &shared.limits());
                }

                if !first {
                    let visible = shared.is_visible();
                    let port_notices = notifications(&prev, &diff, &config.app, visible);
                    let agent_notices = agents_view::notifications(
                        &prev_agents.rows,
                        &agents.rows,
                        &config.app,
                        visible,
                    );
                    let leftover_notices = agents_view::leftover_notifications(
                        &prev_agents.leftovers,
                        &agents.leftovers,
                        &config.app,
                        visible,
                    );
                    for n in quota_notices
                        .iter()
                        .chain(&port_notices)
                        .chain(&agent_notices)
                        .chain(&leftover_notices)
                        .take(MAX_NOTIFICATIONS_PER_TICK)
                    {
                        notify(app, n);
                    }
                }
                first = false;
                tray::refresh(
                    app,
                    &shared.rows(),
                    &agents,
                    &config.app,
                    quota_hot(&quota_poll.last, now_ms()),
                );
            }
            Err(e) => {
                emit_error(app, &e);
                unchanged = 0;
            }
        }

        sleep_until_due(shared, unchanged);
    }
}

struct QuotaPoll {
    last: Vec<AgentLimits>,
    last_check: Option<Instant>,
    limits: yardmaster_agents::quota::LimitPoller,
    announced: yardmaster_agents::Announced,
}

impl QuotaPoll {
    fn new() -> Self {
        Self {
            last: Vec::new(),
            last_check: None,
            limits: yardmaster_agents::quota::LimitPoller::new(
                yardmaster_agents::paths::codex_root(),
            ),
            announced: load_announced(),
        }
    }

    /// Read limits at most once per [`QUOTA_INTERVAL`] or after a refresh, and send
    /// notices for thresholds crossed since the previous reading. Keep notices in
    /// `limits/announced.json` so each threshold is announced once per window.
    fn read(&mut self, shared: &Shared, notify_enabled: bool, full: bool) -> (Vec<Notice>, bool) {
        let limits_changed = shared.limits_dirty.swap(false, Ordering::Relaxed);
        if !full
            && !limits_changed
            && self
                .last_check
                .is_some_and(|t| t.elapsed() < QUOTA_INTERVAL)
        {
            return (Vec::new(), false);
        }
        self.last_check = Some(Instant::now());
        let data_dir = yardmaster_core::config::data_dir();
        let now = self.limits.read(data_dir.as_deref(), full);
        let before = self.announced.clone();
        let (merged, notices) = next_quota(
            &self.last,
            now,
            notify_enabled,
            &mut self.announced,
            now_ms(),
        );
        if self.announced != before {
            if let Some(dir) = data_dir {
                let _ = self.announced.save(&dir);
            }
        }
        shared.set_quota(merged.clone());
        self.last = merged;
        (notices, true)
    }
}

/// The readings to keep (each new one, plus the previous one of a tool missing now)
/// and the notices the new ones deserve. A tool's first reading after launch is not
/// announced for a window the record has never seen (a window already past 80 % is
/// old news, like the first port scan); with notifications off the record still
/// follows the readings.
fn next_quota(
    last: &[AgentLimits],
    now: Vec<AgentLimits>,
    notify_enabled: bool,
    announced: &mut yardmaster_agents::Announced,
    now_ms: u64,
) -> (Vec<AgentLimits>, Vec<Notice>) {
    let mut notices = Vec::new();
    for reading in &now {
        let first = !last.iter().any(|l| l.agent == reading.agent);
        let alerts = announced.update(
            &reading.agent.label(),
            &reading.limits,
            now_ms,
            notify_enabled,
            first,
        );
        notices.extend(alerts.into_iter().map(|a| Notice {
            title: a.title,
            body: a.body,
        }));
    }
    let mut merged = now;
    for old in last {
        if !merged.iter().any(|m| m.agent == old.agent) {
            merged.push(old.clone());
        }
    }
    (merged, notices)
}

/// The record of announced limit thresholds from the last run (empty when none).
fn load_announced() -> yardmaster_agents::Announced {
    yardmaster_core::config::data_dir()
        .map(|d| yardmaster_agents::Announced::load(&d))
        .unwrap_or_default()
}

/// Milliseconds since the Unix epoch, now.
pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Whether any tool's window is at or past 95 % of its limit at `now_ms` (a window
/// past its reset time counts as unused).
#[must_use]
pub fn quota_hot(limits: &[AgentLimits], now_ms: u64) -> bool {
    limits.iter().any(|l| {
        l.limits
            .windows
            .iter()
            .any(|w| w.used_at(now_ms) >= QUOTA_HOT_PERCENT)
    })
}

/// A desktop notification to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// Title line.
    pub title: String,
    /// Body line.
    pub body: String,
}

/// Decide which notifications a tick deserves.
///
/// New ports are announced only while the popover is hidden (the user is already looking
/// otherwise) and only for rows shown by default. Orphans are announced when a row's
/// orphan hint appears; those fire even while visible because the list does not shout.
#[must_use]
pub fn notifications(
    prev: &[PortRow],
    diff: &Diff,
    settings: &yardmaster_core::AppSettings,
    visible: bool,
) -> Vec<Notice> {
    let mut out = Vec::new();

    if settings.notify_new_ports && !visible {
        let fresh: Vec<&PortRow> = diff.added.iter().filter(|r| view::is_shown(r)).collect();
        if fresh.len() > MAX_NOTIFICATIONS_PER_TICK {
            let ports: Vec<String> = fresh.iter().map(|r| r.key.port.to_string()).collect();
            out.push(Notice {
                title: format!("{} new ports", fresh.len()),
                body: ports.join(", "),
            });
        } else {
            for r in fresh {
                out.push(Notice {
                    title: format!("Port {} opened", r.key.port),
                    body: describe(r),
                });
            }
        }
    }

    if settings.notify_orphans {
        let before: HashMap<RowKey, Option<yardmaster_core::OrphanReason>> =
            prev.iter().map(|r| (r.key, r.entry.orphan)).collect();
        let newly_orphaned = diff
            .added
            .iter()
            .chain(diff.updated.iter())
            .filter(|r| r.entry.orphan.is_some() && view::is_shown(r))
            .filter(|r| before.get(&r.key).copied().flatten().is_none());
        for r in newly_orphaned.take(MAX_NOTIFICATIONS_PER_TICK) {
            let reason = r
                .entry
                .orphan
                .map(yardmaster_core::OrphanReason::label)
                .unwrap_or_default();
            out.push(Notice {
                title: format!("Port {} looks orphaned", r.key.port),
                body: format!("{} · {reason}", describe(r)),
            });
        }
    }

    out
}

/// First private IPv4 address of a non-loopback interface, read from the OS interface
/// table (no socket is opened).
fn lan_address(networks: &mut Networks) -> Option<std::net::IpAddr> {
    networks.refresh(true);
    let mut best: Option<std::net::IpAddr> = None;
    for data in networks.values() {
        for net in data.ip_networks() {
            if let std::net::IpAddr::V4(v4) = net.addr {
                if v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() {
                    continue;
                }
                if v4.is_private() {
                    return Some(net.addr);
                }
                best.get_or_insert(net.addr);
            }
        }
    }
    best
}

fn describe(r: &PortRow) -> String {
    let d = &r.display;
    let mut parts = vec![d.title.clone()];
    if let Some(f) = &d.framework {
        parts.push(f.clone());
    }
    if let Some(a) = &d.agent {
        parts.push(a.clone());
    }
    parts.join(" · ")
}

pub(crate) fn notify(app: &AppHandle, notice: &Notice) {
    let result = app
        .notification()
        .builder()
        .title(&notice.title)
        .body(&notice.body)
        .show();
    if let Err(e) = result {
        eprintln!("yardmaster: notification failed: {e}");
    }
}

/// Sleep for the computed interval in slices, waking early on a rescan request or when
/// the popover or main window starts being watched.
fn sleep_until_due(shared: &Shared, unchanged: u32) {
    let started = Instant::now();
    let mut visible = shared.is_watched();
    let mut target = interval(visible, unchanged);
    while started.elapsed() < target {
        if shared.scan_now.swap(false, Ordering::Relaxed) {
            return;
        }
        let now_visible = shared.is_watched();
        if now_visible != visible {
            visible = now_visible;
            target = interval(visible, unchanged);
        }
        thread::sleep(SLICE);
    }
}

fn emit<T: Serialize + Clone>(app: &AppHandle, event: &str, payload: &T) {
    if let Err(e) = app.emit(event, payload.clone()) {
        eprintln!("yardmaster: emit {event} failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yardmaster_core::{
        Agent, AppSettings, BindScope, Category, Classification, OrphanReason, Protocol,
    };

    /// Points `YARDMASTER_CONFIG_DIR` at a folder for one test and puts the previous value
    /// back on drop. Holds a lock meanwhile, so these tests take turns.
    struct ConfigDirGuard(
        Option<std::ffi::OsString>,
        #[allow(dead_code)] std::sync::MutexGuard<'static, ()>,
    );

    impl ConfigDirGuard {
        fn set(dir: &str) -> Self {
            static TURN: Mutex<()> = Mutex::new(());
            let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
            let previous = std::env::var_os("YARDMASTER_CONFIG_DIR");
            std::env::set_var("YARDMASTER_CONFIG_DIR", dir);
            Self(previous, turn)
        }
    }

    impl Drop for ConfigDirGuard {
        fn drop(&mut self) {
            match self.0.take() {
                Some(value) => std::env::set_var("YARDMASTER_CONFIG_DIR", value),
                None => std::env::remove_var("YARDMASTER_CONFIG_DIR"),
            }
        }
    }

    fn entry(port: u16, pid: u32) -> PortEntry {
        PortEntry {
            port,
            protocol: Protocol::Tcp,
            bind_addrs: vec![],
            scope: BindScope::Loopback,
            pid,
            parent_pid: None,
            process_name: "node".into(),
            exe: None,
            cmdline: vec![],
            cwd: None,
            cwd_exists: true,
            started_at: None,
            cpu_percent: 0.0,
            memory_bytes: 0,
            user: None,
            same_user: true,
            project: None,
            agent: None,
            orphan: None,
            classification: Classification {
                category: Category::Dev,
                hidden_by_default: false,
                helper_port: false,
                protected_by_default: false,
            },
        }
    }

    fn row(e: &PortEntry) -> PortRow {
        view::row(e, &Config::default())
    }

    fn reading(agent: Agent, p: f64, resets_at_ms: Option<u64>) -> AgentLimits {
        use yardmaster_agents::{RateLimits, RateWindow};
        AgentLimits {
            agent,
            limits: RateLimits {
                at_ms: 0,
                plan: None,
                windows: vec![
                    RateWindow {
                        used_percent: p,
                        window_minutes: Some(300),
                        resets_at_ms,
                        scope: None,
                    },
                    RateWindow {
                        used_percent: 10.0,
                        window_minutes: Some(10080),
                        resets_at_ms: None,
                        scope: None,
                    },
                ],
                source: None,
                resets: None,
            },
        }
    }

    #[test]
    fn quota_hot_needs_a_live_window_at_95_percent() {
        assert!(!quota_hot(&[], 0));
        assert!(!quota_hot(&[reading(Agent::Codex, 94.9, None)], 0));
        assert!(quota_hot(&[reading(Agent::Codex, 95.0, None)], 0));
        let claude = reading(Agent::ClaudeCode, 99.0, Some(1_000));
        assert!(quota_hot(std::slice::from_ref(&claude), 999));
        // Past its reset the window is unused again.
        assert!(!quota_hot(&[claude], 1_000));
    }

    #[test]
    fn quota_is_tracked_per_tool() {
        let mut rec = yardmaster_agents::Announced::default();
        let t = 1_000;
        let first = vec![reading(Agent::Codex, 50.0, Some(9_000_000))];
        // A tool's first reading is not announced, even past a threshold.
        let now = vec![
            reading(Agent::ClaudeCode, 85.0, Some(9_000_000)),
            reading(Agent::Codex, 60.0, Some(9_000_000)),
        ];
        let (merged, notices) = next_quota(&first, now, true, &mut rec, t);
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(merged.len(), 2);
        // Claude crosses 90; Codex has no reading this time and keeps its last one.
        let (merged, notices) = next_quota(
            &merged,
            vec![reading(Agent::ClaudeCode, 91.0, Some(9_000_000))],
            true,
            &mut rec,
            t,
        );
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].title, "Claude Code 5-hour limit at 91 %");
        assert_eq!(merged.len(), 2);
        assert!(merged.iter().any(|m| m.agent == Agent::Codex));
        // Nothing more for the same window, even with the reset time jittering.
        let (_, notices) = next_quota(
            &merged,
            vec![reading(Agent::ClaudeCode, 96.0, Some(9_000_500))],
            true,
            &mut rec,
            t,
        );
        assert!(notices.is_empty(), "{notices:?}");
        // Notifications off: no notices, the record still follows.
        let mut off = yardmaster_agents::Announced::default();
        let (_, notices) = next_quota(
            &first,
            vec![reading(Agent::Codex, 97.0, Some(9_000_000))],
            false,
            &mut off,
            t,
        );
        assert!(notices.is_empty(), "{notices:?}");
        let (_, notices) = next_quota(
            &first,
            vec![reading(Agent::Codex, 98.0, Some(9_000_000))],
            true,
            &mut off,
            t,
        );
        assert!(notices.is_empty(), "{notices:?}");
    }

    #[test]
    fn interval_backs_off_and_caps() {
        assert_eq!(interval(true, 0), Duration::from_secs(2));
        assert_eq!(interval(true, 6), Duration::from_secs(3));
        assert_eq!(interval(true, 12), Duration::from_secs(4));
        assert_eq!(interval(false, 0), Duration::from_secs(10));
        assert_eq!(interval(false, 6), Duration::from_secs(15));
        assert_eq!(interval(false, 40), Duration::from_secs(20));
        assert!(interval(false, 100) <= MAX_INTERVAL);
    }

    #[test]
    fn showing_the_popover_requests_a_full_scan() {
        // Restored on the way out: `set_var` is process-wide, and a test that leaves it
        // set changes every test that runs after it.
        let _env = ConfigDirGuard::set("/nonexistent/yardmaster-test");
        let s = Shared::new();
        s.full_next.store(false, Ordering::Relaxed);
        s.set_visible(true);
        assert!(s.scan_now.load(Ordering::Relaxed));
        assert!(s.full_next.load(Ordering::Relaxed));
        // Staying visible does not re-request.
        s.scan_now.store(false, Ordering::Relaxed);
        s.set_visible(true);
        assert!(!s.scan_now.load(Ordering::Relaxed));
    }

    #[test]
    fn main_window_counts_as_watched_but_not_as_popover_visible() {
        // Restored on the way out: `set_var` is process-wide, and a test that leaves it
        // set changes every test that runs after it.
        let _env = ConfigDirGuard::set("/nonexistent/yardmaster-test");
        let s = Shared::new();
        s.full_next.store(false, Ordering::Relaxed);
        s.set_dashboard_open(true);
        assert!(s.is_watched());
        assert!(!s.is_visible(), "notifications key off the popover alone");
        assert!(s.full_next.load(Ordering::Relaxed));
        s.set_dashboard_open(false);
        assert!(!s.is_watched());
    }

    #[test]
    fn rescan_request_wakes_the_sleep_early() {
        // Restored on the way out: `set_var` is process-wide, and a test that leaves it
        // set changes every test that runs after it.
        let _env = ConfigDirGuard::set("/nonexistent/yardmaster-test");
        let s = Shared::new();
        s.request_scan();
        let t = Instant::now();
        sleep_until_due(&s, 0);
        assert!(t.elapsed() < Duration::from_secs(1));
    }

    /// Port notifications are off by default; these tests turn them on.
    fn ports_on() -> AppSettings {
        AppSettings {
            notify_new_ports: true,
            notify_orphans: true,
            ..AppSettings::default()
        }
    }

    #[test]
    fn port_notifications_are_off_by_default_and_the_badge_on() {
        let settings = AppSettings::default();
        assert!(!settings.notify_new_ports && !settings.notify_orphans);
        assert!(settings.tray_attention && settings.notify_agents);
    }

    #[test]
    fn new_ports_notify_only_while_hidden() {
        let added = row(&entry(3000, 1));
        let diff = Diff {
            added: vec![added],
            removed: vec![],
            updated: vec![],
        };
        let settings = ports_on();
        assert_eq!(notifications(&[], &diff, &settings, false).len(), 1);
        let got = notifications(&[], &diff, &settings, true);
        assert!(got.is_empty(), "{got:?}");
        let muted = AppSettings {
            notify_new_ports: false,
            ..AppSettings::default()
        };
        let got = notifications(&[], &diff, &muted, false);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn bursts_collapse_into_one_summary() {
        let diff = Diff {
            added: (0..5).map(|i| row(&entry(3000 + i, i.into()))).collect(),
            removed: vec![],
            updated: vec![],
        };
        let n = notifications(&[], &diff, &ports_on(), false);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].title, "5 new ports");
    }

    #[test]
    fn orphan_transition_notifies_once() {
        let before = row(&entry(3000, 1));
        let mut e = entry(3000, 1);
        e.orphan = Some(OrphanReason::AgentSessionEnded);
        let after = row(&e);
        let diff = Diff {
            added: vec![],
            removed: vec![],
            updated: vec![after.clone()],
        };
        let n = notifications(&[before], &diff, &ports_on(), true);
        assert_eq!(n.len(), 1);
        assert!(n[0].body.contains("agent session ended"));
        // Already orphaned before: no repeat.
        let got = notifications(
            std::slice::from_ref(&after),
            &diff,
            &AppSettings::default(),
            true,
        );
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn hidden_rows_never_notify() {
        let mut e = entry(5000, 1);
        e.classification.hidden_by_default = true;
        let diff = Diff {
            added: vec![row(&e)],
            removed: vec![],
            updated: vec![],
        };
        let got = notifications(&[], &diff, &AppSettings::default(), false);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn try_apply_config_aborts_on_error_and_unlocks_config_during_save() {
        // Restored on the way out: `set_var` is process-wide, and a test that leaves it
        // set changes every test that runs after it.
        let _env = ConfigDirGuard::set("/nonexistent/yardmaster-test");
        let s = Shared::new();
        let mut save_called = false;
        let err = s
            .try_apply_config(
                |_| Err::<(), _>("rejected"),
                |_| {
                    save_called = true;
                    Ok(())
                },
            )
            .unwrap_err();
        assert_eq!(err, "rejected");
        assert!(!save_called, "Err must not trigger disk save");

        let (out, save_err) = s
            .try_apply_config(
                |c| {
                    c.app.show_hidden = true;
                    Ok::<_, &str>(42)
                },
                |snapshot| {
                    // Readers must be able to read `s.config()` without deadlocking while
                    // `save` runs.
                    assert!(s.config().app.show_hidden);
                    assert!(snapshot.app.show_hidden);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!((out, save_err), (42, None));
    }

    /// A config folder holding `bytes` as its config file, used through the environment.
    fn config_dir(name: &str, bytes: &[u8]) -> (std::path::PathBuf, ConfigDirGuard) {
        let dir = std::env::temp_dir().join(format!("yardmaster-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), bytes).unwrap();
        let guard = ConfigDirGuard::set(dir.to_str().unwrap());
        (dir, guard)
    }

    fn show_hidden(s: &Shared) -> Option<String> {
        let change = |c: &mut Config| {
            c.app.show_hidden = true;
            Ok::<_, &str>(())
        };
        s.try_apply_config(change, |c| s.save_config(c)).unwrap().1
    }

    #[test]
    fn an_unreadable_config_is_kept_before_the_first_save() {
        // A value this version does not know, as after going back to an older version.
        let bytes = br#"{"labels":{"tcp:3000":"web"},"app":{"theme":"sepia"}}"#;
        let (dir, _env) = config_dir("unread", bytes);
        let s = Shared::new();
        let unread = s.config_payload().unread.unwrap();
        assert!(unread.error.contains("sepia"), "{}", unread.error);
        assert_eq!(unread.kept_at, None);
        assert_eq!(std::fs::read(dir.join("config.json")).unwrap(), bytes);

        assert_eq!(show_hidden(&s), None);
        let bad = dir.join("config.json.bad");
        assert_eq!(std::fs::read(&bad).unwrap(), bytes);
        assert!(Config::load().unwrap().app.show_hidden);
        let payload = s.config_payload();
        assert_eq!(payload.error, None);
        assert_eq!(
            payload.unread.unwrap().kept_at,
            Some(bad.display().to_string())
        );

        // The new file can be read: later changes save over it.
        assert_eq!(show_hidden(&s), None);
        assert!(!dir.join("config.json.bad.1").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unreadable_config_that_cannot_be_moved_is_not_overwritten() {
        let (dir, _env) = config_dir("unmoved", b"{ not json");
        // Every name it could get is taken.
        std::fs::write(dir.join("config.json.bad"), b"0").unwrap();
        for n in 1..100 {
            std::fs::write(dir.join(format!("config.json.bad.{n}")), b"n").unwrap();
        }
        let s = Shared::new();
        for _ in 0..2 {
            assert!(show_hidden(&s).is_some());
            assert!(s.config_payload().error.is_some());
            assert_eq!(s.config_payload().unread.unwrap().kept_at, None);
            assert_eq!(
                std::fs::read(dir.join("config.json")).unwrap(),
                b"{ not json"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
