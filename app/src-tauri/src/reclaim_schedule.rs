//! Reclaim in the background, while the app runs: one growth point a day, the
//! Reclaim notices, and auto clean.
//!
//! One worker thread wakes every few minutes. It:
//! - checks free space on the home volume and, when it falls under
//!   `AppSettings::low_space_gb`, sends one notice (again only after it rose 2 GB above
//!   the limit), when the user allows it (off by default); a click opens Reclaim;
//! - runs auto clean when it is on and due (`Daily` / `Weekly` / `Monthly`: one interval
//!   after the last run, or after the mode was turned on when there is no run yet; a
//!   machine that was asleep or closed runs once when it is back, never a burst;
//!   `LowSpace`: free space under the limit, no run in the last day, and the last run's
//!   Trash batch emptied, because everything goes to the Trash and free space only rises
//!   once it is emptied). The first due run after it was turned on, or after a new target
//!   was ticked, moves nothing: it builds the plan, keeps it as a preview in the
//!   schedule state (`auto-armed.json`: counts and sizes), and sends one notice; the next
//!   due run moves for real. The batch ids of auto runs are kept in that state; when
//!   the user puts an item of one back from the Trash, its target is skipped from then
//!   on until "Include again" (the tick reads the journal; the ticked list is never
//!   edited).
//!   Auto clean is a Quick clean of the safe targets the user ticked:
//!   `plan_clean_with_threads` with `Selection::Safe` (two walker threads), then
//!   `clean_safely`, the same dry run and checks as a click, so
//!   nothing outside the safe class, nothing in use, and nothing written in the last 10
//!   minutes moves, and everything goes to the Trash. The run is recorded in
//!   `data_dir()/reclaim/auto-clean.json` (time, counts, bytes, the Trash batch id;
//!   never a path); the notice carries a size and a count only. The moment Weekly was
//!   turned on is kept in `auto-armed.json` beside it. The cached report drops what
//!   moved and its targets are measured again, as after a click;
//! - measures dev data in the background as `AppSettings::reclaim_scan` asks (`Launch`:
//!   once per run; `Daily` / `Every6Hours`: when the report on hand, saved by the last
//!   run or measured since, is that old), two walker threads; the first check comes 30 s
//!   after launch when a scan is due then, else after 2 minutes;
//! - records today's growth point when there is none yet, from a scan measured today
//!   (the cached one, or a background scan with two walker threads when the cache is
//!   from an earlier day; at most one such forced scan a day). Under `Off` it never
//!   scans for this: the point comes from the next scan the user starts;
//! - hands the cached report and the history to [`crate::reclaim_notify`] for the
//!   worth-cleaning and fast-growth notices (both off by default; neither scans).
//!
//! Every scan the app makes also records its day's point ([`record_history`]).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use yardmaster_core::config::{AppSettings, AutoClean, ReclaimScan};
use yardmaster_space::history::{History, Point};
use yardmaster_space::{
    catalog, clean_safely, plan_clean_with_threads, CleanItem, Cleaned, Env, Selection,
    SpaceReport, Trash,
};

use crate::poller::{self, now_ms, Notice, Shared};
use crate::reclaim_notify;
use crate::sessions::size_label;
use crate::space_cache::SpaceCache;

/// Event sent after auto clean moved something; Reclaim reloads.
pub const EVENT_CHANGED: &str = "reclaim://changed";
/// A day, ms.
pub const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// A week, ms.
pub const WEEK_MS: u64 = 7 * DAY_MS;
/// A month (30 days), ms.
pub const MONTH_MS: u64 = 30 * DAY_MS;
const GB: u64 = 1 << 30;
/// Free space must rise this far above the limit before the low-space notice re-arms.
const REARM_BYTES: u64 = 2 * GB;
/// How often the worker checks.
const TICK: Duration = Duration::from_secs(5 * 60);
/// Nothing runs this soon after launch: the app and the machine settle first.
const STARTUP_DELAY: Duration = Duration::from_secs(2 * 60);
/// The first check when a background scan is due at launch (the saved report is old).
const DUE_DELAY: Duration = Duration::from_secs(30);
/// `ReclaimScan::Every6Hours`, ms.
const SIX_HOURS_MS: u64 = 6 * 60 * 60 * 1000;
/// Walker threads for a background scan.
const BACKGROUND_THREADS: usize = 2;
/// The record of the last auto clean, in the Reclaim state folder.
const AUTO_FILE: &str = "auto-clean.json";
/// When Weekly auto clean was turned on, so its first run comes a week later.
const ARMED_FILE: &str = "auto-armed.json";

/// The last auto clean: when, and how much moved. No paths.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoRun {
    /// When it ran, Unix ms.
    pub at_ms: u64,
    /// Items moved to the Trash.
    pub moved: usize,
    /// Bytes moved.
    pub bytes: u64,
    /// Items that stayed (in use, written recently, gone, …).
    pub refused: usize,
    /// The Trash batch the run moved into (`<ms>-<pid>-<n>`, not a path); `None` when
    /// nothing moved or in a record from before this field.
    #[serde(default)]
    pub batch: Option<String>,
}

/// One target in a pending preview: catalog id, name, and the bytes it would move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewTarget {
    /// Catalog id.
    pub id: String,
    /// Catalog name.
    pub name: String,
    /// Bytes the next run would move from it.
    pub bytes: u64,
}

/// What the first run did instead of moving: the plan it built. Counts, sizes, and
/// catalog names only, never a path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preview {
    /// When the preview was made, Unix ms.
    pub at_ms: u64,
    /// Items the plan holds.
    pub items: usize,
    /// Bytes the plan holds.
    pub bytes: u64,
    /// Per target, biggest first.
    pub targets: Vec<PreviewTarget>,
}

/// The schedule's own state, in `auto-armed.json` beside the last-run record (the file
/// started as the armed time of Weekly, so older files hold only `armed_ms`). Never a
/// path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoState {
    /// When an interval mode was turned on with no run on record.
    pub armed_ms: Option<u64>,
    /// The targets (sorted) a preview or a real run already covered. A target missing
    /// from it makes the next due run a preview first. `None`: nothing covered yet.
    pub confirmed: Option<Vec<String>>,
    /// The preview waiting for the next run.
    pub preview: Option<Preview>,
    /// Trash batches auto clean moved, newest last (at most [`MAX_BATCHES`]), so a
    /// restore from one of them can be told from a restore of a click's batch.
    pub batches: Vec<String>,
    /// Targets auto clean skips because the user put one of their items back.
    pub skipped: Vec<String>,
}

/// Auto batches remembered.
const MAX_BATCHES: usize = 50;

/// Serialises reads and writes of `auto-armed.json` so `auto_clean_include` and
/// `auto_tick` never race or lose updates.
static STATE_LOCK: Mutex<()> = Mutex::new(());

fn load_state_unlocked(state: &Path) -> AutoState {
    fs::read_to_string(state.join(ARMED_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_state_unlocked(state: &Path, auto: &AutoState) -> io::Result<()> {
    let text = serde_json::to_string(auto).map_err(io::Error::other)?;
    crate::util::write_atomic_private(&state.join(ARMED_FILE), text.as_bytes())
}

/// The schedule state in `state`; empty when the file is missing or unreadable.
#[must_use]
pub fn load_state(state: &Path) -> AutoState {
    let _guard = STATE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    load_state_unlocked(state)
}

/// The schedule state from the default location.
#[must_use]
pub fn current_state() -> AutoState {
    state_dir().map(|s| load_state(&s)).unwrap_or_default()
}

#[cfg(test)]
fn save_state(state: &Path, auto: &AutoState) -> io::Result<()> {
    let _guard = STATE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    save_state_unlocked(state, auto)
}

/// Write `auto` when it differs from `saved` (what this tick loaded), then remember it as
/// saved. An "Include again" click can land while the tick runs: a target that left the
/// file's skip list meanwhile stays out of it.
fn persist(state: &Path, saved: &mut AutoState, auto: &AutoState) {
    if auto == saved {
        return;
    }
    let _guard = STATE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let on_disk = load_state_unlocked(state);
    let mut out = auto.clone();
    out.skipped
        .retain(|t| on_disk.skipped.contains(t) || !saved.skipped.contains(t));
    if let Err(e) = save_state_unlocked(state, &out) {
        eprintln!("yardmaster: auto clean state: {e}");
        return;
    }
    *saved = out;
}

/// The ticked targets minus the skipped ones, sorted and without repeats: what a run
/// may touch.
fn effective_targets(settings: &AppSettings, auto: &AutoState) -> Vec<String> {
    let mut ids: Vec<String> = settings
        .auto_clean_targets
        .iter()
        .filter(|t| !auto.skipped.contains(t))
        .cloned()
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// Whether the next due run is a preview: some target in `effective` was never covered.
fn needs_preview(auto: &AutoState, effective: &[String]) -> bool {
    match &auto.confirmed {
        None => true,
        Some(done) => effective.iter().any(|t| !done.contains(t)),
    }
}

/// Add every target that has an item put back from an auto batch to `auto.skipped`;
/// whether anything was added.
fn back_off(auto: &mut AutoState, batches: &[yardmaster_space::TrashBatch]) -> bool {
    let mut added = false;
    for batch in batches.iter().filter(|b| auto.batches.contains(&b.id)) {
        for item in &batch.items {
            let restored = matches!(item.state, yardmaster_space::ItemState::Restored { .. });
            if restored && !auto.skipped.contains(&item.what) {
                auto.skipped.push(item.what.clone());
                added = true;
            }
        }
    }
    added
}

/// Clear `id` from the skip list ("Include again"); it takes a preview again before
/// moving. Returns whether it was skipped.
///
/// # Errors
///
/// Returns a message when the state cannot be written.
pub fn include_again_in(state: &Path, id: &str) -> Result<bool, String> {
    let _guard = STATE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut auto = load_state_unlocked(state);
    let before = auto.skipped.len();
    auto.skipped.retain(|t| t != id);
    if auto.skipped.len() == before {
        return Ok(false);
    }
    save_state_unlocked(state, &auto).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Settings → Reclaim → "Include again": auto clean stops skipping target `id`.
///
/// # Errors
///
/// Returns a message when no state folder is known or it cannot be written.
#[tauri::command]
pub async fn auto_clean_include(id: String) -> Result<(), String> {
    crate::util::blocking(move || {
        let state = state_dir().ok_or_else(|| "No data folder is known.".to_owned())?;
        include_again_in(&state, &id).map(|_| ())
    })
    .await
}

/// The preview of the plan's `items`, per target biggest first.
fn summarize(items: &[CleanItem], at_ms: u64) -> Preview {
    let mut targets: Vec<PreviewTarget> = Vec::new();
    for item in items {
        match targets.iter_mut().find(|t| t.id == item.target) {
            Some(t) => t.bytes += item.measure.bytes,
            None => targets.push(PreviewTarget {
                id: item.target.clone(),
                name: item.target_name.clone(),
                bytes: item.measure.bytes,
            }),
        }
    }
    targets.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.id.cmp(&b.id)));
    Preview {
        at_ms,
        items: items.len(),
        bytes: targets.iter().map(|t| t.bytes).sum(),
        targets,
    }
}

/// The Reclaim state folder, `data_dir()/reclaim`.
fn state_dir() -> Option<PathBuf> {
    Some(yardmaster_core::config::data_dir()?.join("reclaim"))
}

/// The last auto clean on record in `state`.
#[must_use]
pub fn load_last(state: &Path) -> Option<AutoRun> {
    let text = fs::read_to_string(state.join(AUTO_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

/// The last auto clean on record, from the default location.
#[must_use]
pub fn last_run() -> Option<AutoRun> {
    load_last(&state_dir()?)
}

fn save_last(state: &Path, run: &AutoRun) -> io::Result<()> {
    let text = serde_json::to_string(run).map_err(io::Error::other)?;
    crate::util::write_atomic_private(&state.join(AUTO_FILE), text.as_bytes())
}

/// The local day of `ms`, `YYYY-MM-DD`.
fn local_day(ms: u64) -> String {
    yardmaster_agents::usage::local_format(ms, "%Y-%m-%d")
}

/// Keep `report` as its day's growth point. Errors are logged, never shown: history is
/// a picture, not a duty.
pub fn record_history(report: &SpaceReport) {
    let Some(history) = History::default_location() else {
        return;
    };
    let point = Point::of(report, &local_day(report.measured_at_ms));
    if let Err(e) = history.record(point) {
        eprintln!("yardmaster: reclaim history: {e}");
    }
}

/// Start the worker. Returns immediately. First the cache takes the last run's scan
/// (`data_dir()/reclaim/last-scan.json`) and saves every new one there.
pub fn spawn(app: AppHandle, shared: Arc<Shared>, cache: SpaceCache) {
    if let Some(path) = state_dir().map(|s| s.join(yardmaster_space::snapshot::FILE)) {
        let settings = shared.config().app;
        if let Some(env) = yardmaster_agents::reclaim::reclaim_env(&settings) {
            cache.load_saved(&path, &catalog(&env));
        }
        cache.save_to(path);
    }
    let builder = thread::Builder::new().name("yardmaster-reclaim".into());
    if let Err(e) = builder.spawn(move || run(&app, &shared, &cache)) {
        eprintln!("yardmaster: could not start the reclaim worker: {e}");
    }
}

/// What the worker remembers between ticks.
#[derive(Debug, Default)]
struct Memory {
    /// The low-space notice went out and has not re-armed.
    low_notified: bool,
    /// The last auto clean attempt, so a record that cannot be written does not make
    /// it run every tick.
    attempted: Option<u64>,
    /// The day a scan was forced for the growth point, so a point that cannot be
    /// recorded does not start a scan every tick.
    forced_day: Option<String>,
    /// A scheduled background scan ran in this run (`ReclaimScan::Launch` runs one).
    scanned: bool,
}

fn run(app: &AppHandle, shared: &Shared, cache: &SpaceCache) {
    let mode = shared.config().app.reclaim_scan;
    let due = scan_due(mode, cache.measured_at_ms(), false, now_ms());
    thread::sleep(if due { DUE_DELAY } else { STARTUP_DELAY });
    let mut memory = Memory::default();
    loop {
        tick(app, shared, cache, &mut memory);
        thread::sleep(TICK);
    }
}

fn tick(app: &AppHandle, shared: &Shared, cache: &SpaceCache, memory: &mut Memory) {
    let settings = shared.config().app;
    let (Some(env), Some(state)) = (
        yardmaster_agents::reclaim::reclaim_env(&settings),
        state_dir(),
    ) else {
        return;
    };
    let free = yardmaster_space::disk::disk_for(&env.home).map(|d| d.available);
    let limit = u64::from(settings.low_space_gb) * GB;

    if let Some(free) = free {
        let (send, notified) =
            low_space(memory.low_notified, free, limit, settings.notify_low_space);
        memory.low_notified = notified;
        if send {
            let safe = cache
                .cached()
                .map(|r| r.frees_of(yardmaster_space::Class::Safe));
            let overview = crate::dashboard::reclaim_request(None, &[]);
            reclaim_notify::send(app, &low_space_notice(free, safe), overview);
        }
    }

    auto_tick(app, cache, &settings, &env, &state, memory, free);

    if scan_due(
        settings.reclaim_scan,
        cache.measured_at_ms(),
        memory.scanned,
        now_ms(),
    ) {
        memory.scanned = true;
        let targets = catalog(&env);
        let report = cache.get_with(&env, &targets, true, now_ms(), BACKGROUND_THREADS);
        record_history(&report);
    }

    let today = local_day(now_ms());
    let history = History::new(&state);
    let cached_day = cache.cached().map(|r| local_day(r.measured_at_ms));
    let points = history.load();
    let scan = history_scan(
        &today,
        points.last().map(|p| p.day.as_str()),
        cached_day.as_deref(),
        memory.forced_day.as_deref(),
    );
    if scan != HistoryScan::No && settings.reclaim_scan != ReclaimScan::Off {
        let force = scan == HistoryScan::Fresh;
        if force {
            memory.forced_day = Some(today);
        }
        let targets = catalog(&env);
        let report = cache.get_with(&env, &targets, force, now_ms(), BACKGROUND_THREADS);
        record_history(&report);
    }

    // The settings may have changed during a scan; the toggles in force now decide.
    let settings = shared.config().app;
    let report = cache.current();
    reclaim_notify::check(
        app,
        report.as_deref(),
        &settings,
        &env,
        &state,
        &local_day(now_ms()),
    );
}

/// The auto clean step of a tick: learn what the user put back, decide whether a run is
/// due, and make the preview or the real run.
fn auto_tick(
    app: &AppHandle,
    cache: &SpaceCache,
    settings: &AppSettings,
    env: &Env,
    state: &Path,
    memory: &mut Memory,
    free: Option<u64>,
) {
    let limit = u64::from(settings.low_space_gb) * GB;
    let last_run = load_last(state);
    let mut auto = load_state(state);
    let mut before = auto.clone();
    let effective = effective_targets(settings, &auto);
    if settings.auto_clean == AutoClean::Off {
        // Turning it on again starts over: a new interval and a new preview.
        auto.armed_ms = None;
        auto.confirmed = None;
        auto.preview = None;
    } else {
        if !auto.batches.is_empty() {
            if let Some(trash) = Trash::default_location() {
                back_off(&mut auto, &trash.batches().0);
            }
        }
        if last_run.is_some() && auto.confirmed.is_none() {
            // A run from before previews existed already covered what is ticked.
            auto.confirmed = Some(effective.clone());
        }
    }
    let last = last_run
        .as_ref()
        .map(|r| r.at_ms)
        .max(auto.preview.as_ref().map(|p| p.at_ms))
        .max(memory.attempted);
    if interval_ms(settings.auto_clean).is_none() {
        auto.armed_ms = None;
    } else if last.is_none() && auto.armed_ms.is_none() {
        // Turned on just now: the first run comes one interval from here.
        auto.armed_ms = Some(now_ms());
    }
    let armed = auto.armed_ms;
    let trash_pending = settings.auto_clean == AutoClean::LowSpace
        && last_run
            .as_ref()
            .and_then(|r| r.batch.as_deref())
            .is_some_and(|id| {
                Trash::default_location().is_some_and(|t| batch_in_trash(&t.batches().0, id))
            });
    let due = auto_due(
        DueInput {
            mode: settings.auto_clean,
            has_targets: !effective.is_empty(),
            last_ms: last,
            armed_ms: armed,
            free,
            limit,
            trash_pending,
        },
        now_ms(),
    );
    if due && needs_preview(&auto, &effective) {
        memory.attempted = Some(now_ms());
        let preview = auto_preview(&effective, env);
        if preview.items > 0 {
            reclaim_notify::send(
                app,
                &reclaim_notify::auto_preview_notice(preview.bytes, preview.targets.len()),
                crate::dashboard::reclaim_request(None, &[]),
            );
        }
        auto.preview = Some(preview);
        auto.confirmed = Some(effective.clone());
    } else if due {
        memory.attempted = Some(now_ms());
        if let Some((run, moved)) = auto_clean(&effective, env) {
            if let Err(e) = save_last(state, &run) {
                eprintln!("yardmaster: auto clean record: {e}");
            }
            auto.preview = None;
            auto.confirmed = Some(effective.clone());
            if let Some(batch) = &run.batch {
                auto.batches.push(batch.clone());
                let extra = auto.batches.len().saturating_sub(MAX_BATCHES);
                auto.batches.drain(..extra);
            }
            persist(state, &mut before, &auto);
            if run.moved > 0 {
                cache.patch(&moved, yardmaster_space::disk::disk_for(&env.home).as_ref());
                if let Some(sessions) = app.try_state::<crate::history::SessionCache>() {
                    sessions.invalidate();
                }
                crate::agent_data_map::invalidate();
                poller::notify(app, &auto_notice(&run));
                if let Err(e) = app.emit(EVENT_CHANGED, ()) {
                    eprintln!("yardmaster: emit {EVENT_CHANGED} failed: {e}");
                }
                cache.refresh(env, &catalog(env), BACKGROUND_THREADS);
            }
        }
    }
    persist(state, &mut before, &auto);
}

/// Whether the scheduled background scan is due at `now_ms`: never under `Off`; once per
/// run under `Launch`; under `Daily` and `Every6Hours` when nothing is measured or the
/// report on hand (`measured_ms`) is that old. A time in the future (the clock moved
/// back) counts as long ago.
fn scan_due(mode: ReclaimScan, measured_ms: Option<u64>, scanned: bool, now_ms: u64) -> bool {
    let older = |gap: u64| measured_ms.is_none_or(|m| m > now_ms || now_ms - m >= gap);
    match mode {
        ReclaimScan::Off => false,
        ReclaimScan::Launch => !scanned,
        ReclaimScan::Daily => older(DAY_MS),
        ReclaimScan::Every6Hours => older(SIX_HOURS_MS),
    }
}

/// What the worker does for today's growth point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryScan {
    /// Today already has a point.
    No,
    /// Take the cached report (or a scan when it is old): it was measured today.
    Cached,
    /// The cached report is from an earlier day: measure again.
    Fresh,
}

/// Whether today needs a point and where it comes from. A report measured on an
/// earlier day would stamp the point with that day and leave today empty until the
/// cache expires, so it forces one scan, at most once a day (`forced_day`).
fn history_scan(
    today: &str,
    last_point_day: Option<&str>,
    cached_day: Option<&str>,
    forced_day: Option<&str>,
) -> HistoryScan {
    if last_point_day == Some(today) {
        HistoryScan::No
    } else if cached_day.is_some_and(|d| d != today) && forced_day != Some(today) {
        HistoryScan::Fresh
    } else {
        HistoryScan::Cached
    }
}

/// Whether the Trash batch `id` still holds anything.
fn batch_in_trash(batches: &[yardmaster_space::TrashBatch], id: &str) -> bool {
    batches.iter().any(|b| b.id == id && b.bytes_in_trash > 0)
}

/// Whether to send the notice now and the new "notified" flag: once when free space is
/// under `limit`, re-armed only after it rose [`REARM_BYTES`] above it. The flag is set
/// only when a notice goes out (`enabled`), so turning notices on while space is low
/// still notifies once.
fn low_space(notified: bool, free: u64, limit: u64, enabled: bool) -> (bool, bool) {
    if free < limit {
        if enabled && !notified {
            (true, true)
        } else {
            (false, notified)
        }
    } else if free >= limit.saturating_add(REARM_BYTES) {
        (false, false)
    } else {
        (false, notified)
    }
}

/// How often an interval mode runs, ms; `None` for `Off` and `LowSpace`. A month is 30
/// days.
fn interval_ms(mode: AutoClean) -> Option<u64> {
    match mode {
        AutoClean::Daily => Some(DAY_MS),
        AutoClean::Weekly => Some(WEEK_MS),
        AutoClean::Monthly => Some(MONTH_MS),
        AutoClean::Off | AutoClean::LowSpace => None,
    }
}

/// What [`auto_due`] decides from.
#[derive(Debug, Clone, Copy)]
struct DueInput {
    mode: AutoClean,
    /// Something is ticked and not skipped.
    has_targets: bool,
    /// The last run or preview (or attempt), Unix ms.
    last_ms: Option<u64>,
    /// When an interval mode was turned on with no run yet.
    armed_ms: Option<u64>,
    /// Free bytes on the home volume.
    free: Option<u64>,
    /// The low-space limit, bytes.
    limit: u64,
    /// The last run's Trash batch still holds bytes.
    trash_pending: bool,
}

/// Whether auto clean should run at `now_ms`: never while off or with nothing to move;
/// daily, weekly, and monthly one interval after the last run (or preview), or after
/// `armed_ms` (when the mode was turned on) when there is none yet, never with neither.
/// A machine that slept through several intervals is due once: the run it makes starts
/// the next interval, so there is no burst. On low space when free space is under
/// `limit`, the last run is a day old, and its Trash batch is no longer in the Trash
/// (`trash_pending`: space only comes free once the Trash is emptied, so cleaning again
/// would only move what was rebuilt meanwhile). A time in the future (the clock moved
/// back) counts as long ago.
fn auto_due(input: DueInput, now_ms: u64) -> bool {
    if !input.has_targets {
        return false;
    }
    let since = |from: Option<u64>, gap: u64| from.is_none_or(|l| l > now_ms || now_ms - l >= gap);
    match (input.mode, interval_ms(input.mode)) {
        (_, Some(gap)) => {
            let from = input.last_ms.or(input.armed_ms);
            from.is_some() && since(from, gap)
        }
        (AutoClean::LowSpace, None) => {
            input.free.is_some_and(|f| f < input.limit)
                && since(input.last_ms, DAY_MS)
                && !input.trash_pending
        }
        _ => false,
    }
}

/// The plan of the ticked safe `targets`, the same dry run a real run starts with.
fn auto_plan(targets: &[String], env: &Env) -> yardmaster_space::CleanPlan {
    let selection = Selection::Safe {
        targets: Some(targets.to_vec()),
    };
    plan_clean_with_threads(&catalog(env), env, &selection, BACKGROUND_THREADS)
}

/// The first run: the plan a real run would execute, kept as a preview and not moved.
fn auto_preview(targets: &[String], env: &Env) -> Preview {
    let plan = auto_plan(targets, env);
    summarize(plan.items(), now_ms())
}

/// One auto clean: the dry run of the ticked safe targets, then the move, checked
/// item by item like a click, with the items that moved. `None` when no Trash is known.
fn auto_clean(targets: &[String], env: &Env) -> Option<(AutoRun, Vec<Cleaned>)> {
    let trash = Trash::default_location()?;
    let plan = auto_plan(targets, env);
    let at_ms = now_ms();
    if plan.items().is_empty() {
        let run = AutoRun {
            at_ms,
            refused: plan.refused().len(),
            ..AutoRun::default()
        };
        return Some((run, Vec::new()));
    }
    let report = clean_safely(&plan, &trash);
    let run = AutoRun {
        at_ms,
        moved: report.moved.len(),
        bytes: report.bytes,
        refused: plan.refused().len() + report.refused.len() + report.failed.len(),
        batch: report.batch,
    };
    Some((run, report.moved))
}

fn auto_notice(run: &AutoRun) -> Notice {
    Notice {
        title: format!("Auto clean moved {} to the Trash", size_label(run.bytes)),
        body: format!(
            "{} from safe caches. Empty the Trash to free the space; put anything back from \
             Reclaim → Moved to the Trash.",
            if run.moved == 1 {
                "1 item".to_owned()
            } else {
                format!("{} items", run.moved)
            }
        ),
    }
}

fn low_space_notice(free: u64, safe: Option<u64>) -> Notice {
    Notice {
        title: format!("Disk space is low: {} free", size_label(free)),
        body: match safe {
            Some(b) if b > 0 => format!(
                "Reclaim can move {} of safe caches to the Trash.",
                size_label(b)
            ),
            _ => "Open Reclaim to see what development data can go.".to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yardmaster_space::plan_clean;

    fn settings(mode: AutoClean, targets: &[&str]) -> AppSettings {
        AppSettings {
            auto_clean: mode,
            auto_clean_targets: targets.iter().map(|t| (*t).to_owned()).collect(),
            ..AppSettings::default()
        }
    }

    #[test]
    fn scheduled_scans_follow_the_setting() {
        let now = 10 * DAY_MS;
        let hour = 60 * 60 * 1000;
        assert!(!scan_due(ReclaimScan::Off, None, false, now));
        assert!(scan_due(ReclaimScan::Launch, Some(now), false, now));
        assert!(
            !scan_due(ReclaimScan::Launch, None, true, now),
            "once per run"
        );
        assert!(
            scan_due(ReclaimScan::Daily, None, true, now),
            "nothing measured"
        );
        assert!(!scan_due(
            ReclaimScan::Daily,
            Some(now - 23 * hour),
            true,
            now
        ));
        assert!(scan_due(ReclaimScan::Daily, Some(now - DAY_MS), true, now));
        assert!(!scan_due(
            ReclaimScan::Every6Hours,
            Some(now - 5 * hour),
            true,
            now
        ));
        assert!(scan_due(
            ReclaimScan::Every6Hours,
            Some(now - 6 * hour),
            true,
            now
        ));
        assert!(
            scan_due(ReclaimScan::Daily, Some(now + hour), true, now),
            "a time in the future counts as long ago"
        );
    }

    /// A `DueInput` with the common defaults: something ticked, no armed time, plenty of
    /// space, Trash empty.
    fn input(mode: AutoClean, last: Option<u64>) -> DueInput {
        DueInput {
            mode,
            has_targets: true,
            last_ms: last,
            armed_ms: None,
            free: Some(100 * GB),
            limit: GB,
            trash_pending: false,
        }
    }

    #[test]
    fn auto_clean_never_runs_while_off_or_with_nothing_to_move() {
        let now = 100 * WEEK_MS;
        let low = DueInput {
            free: Some(0),
            ..input(AutoClean::LowSpace, None)
        };
        assert!(!auto_due(input(AutoClean::Off, Some(0)), now));
        for mode in [AutoClean::Daily, AutoClean::Weekly, AutoClean::Monthly] {
            let none = DueInput {
                has_targets: false,
                ..input(mode, Some(0))
            };
            assert!(!auto_due(none, now), "{mode:?}");
        }
        assert!(!auto_due(
            DueInput {
                has_targets: false,
                ..low
            },
            now
        ));
        assert!(auto_due(low, now));
    }

    #[test]
    fn each_interval_runs_one_interval_after_the_last_run() {
        let last = 100 * WEEK_MS;
        for (mode, gap) in [
            (AutoClean::Daily, DAY_MS),
            (AutoClean::Weekly, WEEK_MS),
            (AutoClean::Monthly, 30 * DAY_MS),
        ] {
            assert_eq!(interval_ms(mode), Some(gap));
            let s = input(mode, Some(last));
            assert!(!auto_due(s, last + gap - 1), "{mode:?} just before");
            assert!(auto_due(s, last + gap), "{mode:?} on time");
            assert!(auto_due(s, last - DAY_MS), "{mode:?}: clock moved back");
        }
        assert_eq!(interval_ms(AutoClean::Off), None);
        assert_eq!(interval_ms(AutoClean::LowSpace), None);
    }

    #[test]
    fn a_missed_run_is_made_up_once_and_never_as_a_burst() {
        // The machine slept through five weeks: due once, then the run it makes
        // starts the next interval.
        let last = 100 * WEEK_MS;
        let back = last + 5 * WEEK_MS + 3 * DAY_MS;
        assert!(auto_due(input(AutoClean::Weekly, Some(last)), back));
        // The worker records the attempt at `back`; the next tick is not due.
        assert!(!auto_due(
            input(AutoClean::Weekly, Some(back)),
            back + 5 * 60_000
        ));
        assert!(!auto_due(
            input(AutoClean::Weekly, Some(back)),
            back + WEEK_MS - 1
        ));
        assert!(auto_due(
            input(AutoClean::Weekly, Some(back)),
            back + WEEK_MS
        ));
        let daily = last + 40 * DAY_MS;
        assert!(auto_due(input(AutoClean::Daily, Some(last)), daily));
        assert!(!auto_due(input(AutoClean::Daily, Some(daily)), daily + 1));
    }

    #[test]
    fn an_interval_with_no_record_waits_one_interval_from_when_it_was_armed() {
        let armed = 100 * WEEK_MS;
        for (mode, gap) in [
            (AutoClean::Daily, DAY_MS),
            (AutoClean::Weekly, WEEK_MS),
            (AutoClean::Monthly, MONTH_MS),
        ] {
            let go = |armed, now| {
                auto_due(
                    DueInput {
                        armed_ms: armed,
                        ..input(mode, None)
                    },
                    now,
                )
            };
            assert!(!go(None, armed), "nothing to count from: not at once");
            assert!(!go(Some(armed), armed + 5 * 60_000), "minutes after on");
            assert!(!go(Some(armed), armed + gap - 1));
            assert!(go(Some(armed), armed + gap));
        }
        // A real run wins over the armed time.
        let s = DueInput {
            armed_ms: Some(armed),
            ..input(AutoClean::Weekly, Some(armed + WEEK_MS))
        };
        assert!(!auto_due(s, armed + WEEK_MS + DAY_MS));
    }

    #[test]
    fn low_space_runs_under_the_limit_at_most_once_a_day() {
        let now = 100 * WEEK_MS;
        let s = |last, free| DueInput {
            free,
            limit: 15 * GB,
            ..input(AutoClean::LowSpace, last)
        };
        assert!(!auto_due(s(None, Some(20 * GB)), now), "enough space");
        assert!(!auto_due(s(None, None), now), "free space unknown");
        assert!(auto_due(s(None, Some(10 * GB)), now));
        assert!(!auto_due(s(Some(now - DAY_MS + 1), Some(10 * GB)), now));
        assert!(auto_due(s(Some(now - DAY_MS), Some(10 * GB)), now));
    }

    #[test]
    fn low_space_waits_while_the_last_batch_is_still_in_the_trash() {
        let now = 100 * WEEK_MS;
        let s = |trash_pending| DueInput {
            free: Some(10 * GB),
            limit: 15 * GB,
            trash_pending,
            ..input(AutoClean::LowSpace, Some(now - 3 * DAY_MS))
        };
        assert!(!auto_due(s(true), now));
        assert!(auto_due(s(false), now));
    }

    #[test]
    fn the_first_due_run_is_a_preview_and_a_new_target_needs_one_too() {
        let none = AutoState::default();
        let ids = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(needs_preview(&none, &ids(&["npm"])), "nothing covered yet");
        let done = AutoState {
            confirmed: Some(ids(&["go", "npm"])),
            ..AutoState::default()
        };
        assert!(!needs_preview(&done, &ids(&["go", "npm"])));
        assert!(!needs_preview(&done, &ids(&["npm"])), "unticking is fine");
        assert!(needs_preview(&done, &ids(&["go", "npm", "xcode"])));
    }

    #[test]
    fn a_preview_adds_up_plan_items_per_target_biggest_first() {
        let item = |target: &str, name: &str, bytes| CleanItem {
            confirmed: false,
            in_use: vec![],
            target: target.to_owned(),
            target_name: name.to_owned(),
            label: "x".to_owned(),
            class: yardmaster_space::Class::Safe,
            paths: vec![PathBuf::from("/h/x")],
            measure: yardmaster_space::Measure {
                bytes,
                frees: bytes,
                ..yardmaster_space::Measure::default()
            },
        };
        let p = summarize(
            &[
                item("npm", "npm cache", GB),
                item("xcode", "Xcode DerivedData", 2 * GB),
                item("npm", "npm cache", GB / 2),
            ],
            9,
        );
        assert_eq!((p.at_ms, p.items, p.bytes), (9, 3, 3 * GB + GB / 2));
        let got: Vec<(&str, u64)> = p.targets.iter().map(|t| (t.id.as_str(), t.bytes)).collect();
        assert_eq!(got, [("xcode", 2 * GB), ("npm", GB + GB / 2)]);
        assert_eq!(summarize(&[], 1).items, 0);
        let json = serde_json::to_string(&p).unwrap();
        assert!(!json.contains("/h/x"), "no paths in the state");
    }

    fn batch(id: &str, items: &[(&str, bool)]) -> yardmaster_space::TrashBatch {
        yardmaster_space::TrashBatch {
            id: id.to_owned(),
            at_ms: 1,
            bytes_in_trash: 1,
            items: items
                .iter()
                .enumerate()
                .map(|(n, (what, restored))| yardmaster_space::TrashedItem {
                    batch: id.to_owned(),
                    item: u32::try_from(n).unwrap(),
                    what: (*what).to_owned(),
                    label: (*what).to_owned(),
                    bytes: 1,
                    paths: Vec::new(),
                    state: if *restored {
                        yardmaster_space::ItemState::Restored { at_ms: 5 }
                    } else {
                        yardmaster_space::ItemState::InTrash
                    },
                })
                .collect(),
        }
    }

    #[test]
    fn putting_an_item_back_from_an_auto_batch_skips_its_target() {
        let mut auto = AutoState {
            batches: vec!["1-1-0".to_owned()],
            ..AutoState::default()
        };
        let batches = [
            batch("1-1-0", &[("npm-cache", true), ("go-build-cache", false)]),
            // A click's batch (not an auto one): restoring from it changes nothing.
            batch("2-2-0", &[("cargo-registry", true)]),
        ];
        assert!(back_off(&mut auto, &batches));
        assert_eq!(auto.skipped, ["npm-cache"]);
        assert!(
            !back_off(&mut auto, &batches),
            "nothing new the second time"
        );
        // The ticked list is left alone; the run's targets drop the skipped one.
        let s = settings(AutoClean::Daily, &["go-build-cache", "npm-cache"]);
        assert_eq!(effective_targets(&s, &auto), ["go-build-cache"]);
        assert_eq!(s.auto_clean_targets.len(), 2);
    }

    #[test]
    fn include_again_clears_one_target_and_keeps_the_rest() {
        let state = std::env::temp_dir().join(format!("ym-include-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        let auto = AutoState {
            skipped: vec!["npm-cache".to_owned(), "go-build-cache".to_owned()],
            batches: vec!["1-1-0".to_owned()],
            ..AutoState::default()
        };
        save_state(&state, &auto).unwrap();
        assert_eq!(include_again_in(&state, "npm-cache"), Ok(true));
        assert_eq!(include_again_in(&state, "npm-cache"), Ok(false));
        let got = load_state(&state);
        assert_eq!(got.skipped, ["go-build-cache"]);
        assert_eq!(got.batches, ["1-1-0"]);
        fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn an_include_again_click_during_a_tick_is_not_overwritten() {
        let state = std::env::temp_dir().join(format!("ym-persist-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        let loaded = AutoState {
            skipped: vec!["npm-cache".to_owned()],
            ..AutoState::default()
        };
        save_state(&state, &loaded).unwrap();
        // The tick loaded the skip list, then the user clicked Include again ...
        assert_eq!(include_again_in(&state, "npm-cache"), Ok(true));
        // ... and the tick adds a preview (and a new skip) and saves.
        let mut saved = loaded.clone();
        let mut next = loaded;
        next.skipped.push("go-build-cache".to_owned());
        next.preview = Some(Preview::default());
        persist(&state, &mut saved, &next);
        let got = load_state(&state);
        assert_eq!(got.skipped, ["go-build-cache"]);
        assert!(got.preview.is_some());
        fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn the_status_names_every_cadence_the_preview_and_what_is_skipped() {
        let env = Env::new(
            Path::new("/nonexistent-home"),
            yardmaster_space::Os::Mac,
            &[],
        );
        let targets = catalog(&env);
        assert!(targets.iter().any(|t| t.id == "npm-cache"));
        let status = |mode, state: &AutoState, last: Option<&AutoRun>, now| {
            let mut s = settings(mode, &["npm-cache"]);
            s.low_space_gb = 15;
            crate::space_view::auto_status_with(&s, last, state, &targets, None, None, now)
        };
        let fresh = AutoState::default();
        let now = 100 * MONTH_MS;
        assert_eq!(status(AutoClean::Off, &fresh, None, now).next, None);
        for (mode, text) in [
            (AutoClean::Daily, "First run a day after it was turned on."),
            (
                AutoClean::Weekly,
                "First run a week after it was turned on.",
            ),
            (
                AutoClean::Monthly,
                "First run a month after it was turned on.",
            ),
        ] {
            assert_eq!(status(mode, &fresh, None, now).next.as_deref(), Some(text));
        }
        let run = AutoRun {
            at_ms: now - 2 * DAY_MS,
            ..AutoRun::default()
        };
        let next = |mode| status(mode, &fresh, Some(&run), now).next.unwrap();
        assert_eq!(next(AutoClean::Daily), "Next run in a few minutes.");
        assert_eq!(next(AutoClean::Weekly), "Next run in about 5 days.");
        assert_eq!(next(AutoClean::Monthly), "Next run in about 28 days.");
        assert!(next(AutoClean::LowSpace).contains("15 GB"));

        let pending = AutoState {
            preview: Some(Preview {
                at_ms: now - DAY_MS,
                items: 2,
                bytes: 3 * GB + GB / 10,
                targets: vec![PreviewTarget {
                    id: "npm-cache".to_owned(),
                    name: "npm cache".to_owned(),
                    bytes: 3 * GB + GB / 10,
                }],
            }),
            skipped: vec!["go-build-cache".to_owned()],
            ..AutoState::default()
        };
        let got = status(AutoClean::Weekly, &pending, None, now);
        let preview = got.preview.expect("a pending preview");
        assert_eq!(preview.summary, "Next run moves about 3.1 GB");
        assert_eq!(preview.targets[0].size, "3.1 GB");
        assert_eq!(got.next.as_deref(), Some("Next run in about 6 days."));
        assert_eq!(got.skipped.len(), 1);
        assert_eq!(got.skipped[0].id, "go-build-cache");
        assert_ne!(got.skipped[0].name, "go-build-cache", "the catalog name");
        assert!(status(AutoClean::Off, &pending, None, now)
            .preview
            .is_none());
    }

    #[test]
    fn the_state_reads_the_old_armed_file_and_round_trips() {
        let state = std::env::temp_dir().join(format!("ym-armed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        assert_eq!(load_state(&state), AutoState::default());
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join(ARMED_FILE), r#"{"armed_ms":77}"#).unwrap();
        let old = load_state(&state);
        assert_eq!(old.armed_ms, Some(77));
        assert_eq!(old.confirmed, None);
        let full = AutoState {
            armed_ms: Some(1),
            confirmed: Some(vec!["npm-cache".to_owned()]),
            preview: Some(Preview {
                at_ms: 2,
                items: 3,
                bytes: 4,
                targets: vec![PreviewTarget {
                    id: "npm-cache".to_owned(),
                    name: "npm cache".to_owned(),
                    bytes: 4,
                }],
            }),
            batches: vec!["1-2-3".to_owned()],
            skipped: vec!["go-build-cache".to_owned()],
        };
        save_state(&state, &full).unwrap();
        assert_eq!(load_state(&state), full);
        fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn a_batch_counts_as_pending_only_while_bytes_are_in_the_trash() {
        let batch = |id: &str, bytes| yardmaster_space::TrashBatch {
            id: id.to_owned(),
            at_ms: 1,
            bytes_in_trash: bytes,
            items: Vec::new(),
        };
        let batches = [batch("1-2-0", 5), batch("3-4-0", 0)];
        assert!(batch_in_trash(&batches, "1-2-0"));
        assert!(!batch_in_trash(&batches, "3-4-0"), "emptied");
        assert!(!batch_in_trash(&batches, "9-9-9"), "unknown");
    }

    #[test]
    fn the_last_run_reads_old_records_without_a_batch() {
        let run: AutoRun =
            serde_json::from_str(r#"{"at_ms":1,"moved":2,"bytes":3,"refused":0}"#).unwrap();
        assert_eq!(run.batch, None);
    }

    #[test]
    fn the_low_space_notice_goes_once_and_re_arms_above_the_limit() {
        let limit = 15 * GB;
        let (notify, flag) = low_space(false, 10 * GB, limit, true);
        assert!(notify && flag);
        let (notify, flag) = low_space(flag, 9 * GB, limit, true);
        assert!(!notify && flag, "still low: no second notice");
        let (notify, flag) = low_space(flag, 16 * GB, limit, true);
        assert!(!notify && flag, "just above the limit: not re-armed yet");
        let (notify, flag) = low_space(flag, 17 * GB, limit, true);
        assert!(!notify && !flag, "re-armed");
        assert!(low_space(flag, 14 * GB, limit, true).0);
    }

    #[test]
    fn turning_notices_on_while_space_is_low_still_notifies() {
        let limit = 15 * GB;
        let (send, flag) = low_space(false, 10 * GB, limit, false);
        assert!(!send && !flag, "off: nothing sent, nothing remembered");
        let (send, flag) = low_space(flag, 10 * GB, limit, true);
        assert!(send && flag, "turned on while low: one notice");
    }

    #[test]
    fn the_growth_point_comes_from_a_report_measured_today() {
        use HistoryScan::{Cached, Fresh, No};
        let today = "2026-12-05";
        assert_eq!(
            history_scan(today, Some(today), Some("2026-12-04"), None),
            No
        );
        assert_eq!(history_scan(today, Some("2026-12-04"), None, None), Cached);
        assert_eq!(
            history_scan(today, Some("2026-12-04"), Some(today), None),
            Cached,
            "cached report is from today"
        );
        assert_eq!(
            history_scan(today, Some("2026-12-04"), Some("2026-12-04"), None),
            Fresh,
            "yesterday's report would stamp yesterday"
        );
        assert_eq!(
            history_scan(today, Some("2026-12-04"), Some("2026-12-04"), Some(today)),
            Cached,
            "one forced scan a day"
        );
    }

    #[test]
    fn notices_carry_sizes_and_counts_only() {
        let run = AutoRun {
            at_ms: 1,
            moved: 12,
            bytes: 3 * GB,
            refused: 2,
            batch: None,
        };
        let n = auto_notice(&run);
        assert_eq!(n.title, "Auto clean moved 3.0 GB to the Trash");
        assert!(n.body.starts_with("12 items from safe caches."));
        assert!(n.body.contains("Empty the Trash to free"), "{}", n.body);
        assert!(!n.body.contains('/'));
        let low = low_space_notice(9 * GB, Some(12 * GB));
        assert_eq!(low.title, "Disk space is low: 9.0 GB free");
        assert!(low.body.contains("12.0 GB"));
        assert!(low_space_notice(9 * GB, None)
            .body
            .starts_with("Open Reclaim"));
    }

    #[test]
    fn the_last_run_round_trips_through_its_file() {
        let dir = std::env::temp_dir().join(format!("ym-auto-clean-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert!(load_last(&dir).is_none());
        let run = AutoRun {
            at_ms: 42,
            moved: 3,
            bytes: 900,
            refused: 1,
            batch: Some("1-2-3".to_owned()),
        };
        save_last(&dir, &run).unwrap();
        assert_eq!(load_last(&dir), Some(run));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn auto_clean_moves_only_ticked_safe_targets_in_a_temporary_home() {
        let root = std::env::temp_dir().join(format!("ym-auto-run-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let home = root.join("home");
        let env = Env::new(&home, yardmaster_space::Os::Mac, &[]);
        // Two safe caches; only npm is ticked. Old enough not to count as recent.
        let npm = home.join(".npm/_cacache");
        let go = home.join("Library/Caches/go-build");
        for dir in [&npm, &go] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("blob"), vec![7u8; 8192]).unwrap();
            let old = std::time::SystemTime::now() - Duration::from_secs(3600);
            fs::File::options()
                .write(true)
                .open(dir.join("blob"))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        let targets = catalog(&env);
        let ids: Vec<&str> = targets
            .iter()
            .filter(|t| t.paths.iter().any(|p| p == &npm || npm.starts_with(p)))
            .map(|t| t.id)
            .collect();
        assert!(!ids.is_empty(), "the catalog knows the npm cache");
        let plan = plan_clean(
            &targets,
            &env,
            &Selection::Safe {
                targets: Some(ids.iter().map(|s| (*s).to_owned()).collect()),
            },
        );
        assert!(plan
            .items()
            .iter()
            .all(|i| ids.contains(&i.target.as_str())));
        assert!(
            plan.items()
                .iter()
                .all(|i| !i.paths.iter().any(|p| p.starts_with(&go))),
            "an unticked cache is never planned"
        );
        // A ticked id that is not safe is ignored by Selection::Safe.
        let review: Vec<String> = targets
            .iter()
            .filter(|t| t.class != yardmaster_space::Class::Safe)
            .map(|t| t.id.to_owned())
            .collect();
        let none = plan_clean(
            &targets,
            &env,
            &Selection::Safe {
                targets: Some(review),
            },
        );
        let found = none.items();
        assert!(found.is_empty(), "{found:?}");
        fs::remove_dir_all(&root).unwrap();
    }
}
