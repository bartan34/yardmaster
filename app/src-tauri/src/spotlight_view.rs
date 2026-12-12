//! The Spotlight page (macOS): Tauri commands over `yardmaster-space`'s `spotlight`
//! module, a process-wide cache of the last measured report, and two background
//! threads (a once-a-minute sampler of Spotlight's own processes for the impact box, and
//! a slow measurement of how often each folder changes).
//!
//! Nothing here writes Spotlight's privacy list except `spotlight_apply` and
//! `spotlight_apply_off`, each from a click, each through `spotlight::apply`. The
//! background threads only read.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use yardmaster_core::{ImpactRange, SpotlightSettings};
use yardmaster_space::spotlight::apply::{self, Context, Plan};
use yardmaster_space::spotlight::impact::{self, Impact, Recorder, Sample};
use yardmaster_space::spotlight::powerlog::{self, CpuHour};
use yardmaster_space::spotlight::{
    self, choices, norm, report, Api, ApplyReport, FolderPreview, Forbidden, Potential,
    SpotlightReport, Status, SystemRunner,
};
use yardmaster_space::Env;

use crate::poller::Shared;
use crate::util::blocking;

/// Emitted after an apply changed the privacy list.
pub const EVENT_CHANGED: &str = "spotlight://changed";

/// System Settings' Spotlight pane.
const SETTINGS_URL: &str = "x-apple.systempreferences:com.apple.Spotlight-Settings.extension";

/// How often the sampler reads Spotlight's processes.
const SAMPLE_EVERY: Duration = Duration::from_secs(60);
/// How often the skipped-changes count is recomputed.
const SKIPPED_EVERY: Duration = Duration::from_secs(10 * 60);
/// Stored change counts older than this are measured again.
const CHURN_MAX_AGE_MS: u64 = 30 * 60 * 1000;
const HOUR_MS: u64 = 60 * 60 * 1000;

type SharedState<'a> = State<'a, Arc<Shared>>;

static CACHE: OnceLock<Mutex<Option<SpotlightReport>>> = OnceLock::new();
static LATEST: Mutex<Option<Sample>> = Mutex::new(None);
/// The sampler's recorder, shared so the box can show the open hour and quitting can
/// write it to the log.
static RECORDER: Mutex<Option<Recorder>> = Mutex::new(None);
/// powerlog's hours and when they were read; read again after [`HISTORY_EVERY`].
static HISTORY: Mutex<Option<(Instant, Option<Vec<CpuHour>>)>> = Mutex::new(None);
/// powerlog writes an interval every 5 to 45 minutes; reading it more often adds
/// nothing.
const HISTORY_EVERY: Duration = Duration::from_secs(5 * 60);
static CHURN_RUNNING: AtomicBool = AtomicBool::new(false);

fn cache() -> &'static Mutex<Option<SpotlightReport>> {
    CACHE.get_or_init(|| Mutex::new(None))
}

/// The last measured page: in memory, else the copy saved by the last run (so the page
/// opens at once after a restart; measuring takes seconds).
fn cache_get() -> Option<SpotlightReport> {
    let mut guard = cache().lock().unwrap_or_else(PoisonError::into_inner);
    if guard.is_none() {
        *guard = data_dir()
            .ok()
            .and_then(|d| spotlight::load_last_report(&d));
    }
    guard.clone()
}

fn cache_set(report: &SpotlightReport) {
    *cache().lock().unwrap_or_else(PoisonError::into_inner) = Some(report.clone());
    if let Ok(d) = data_dir() {
        if let Err(e) = spotlight::save_last_report(&d, report) {
            eprintln!("yardmaster: spotlight last report: {e}");
        }
    }
}

/// Brings the cached page up to date with an apply's results (no measuring), so the
/// page does not show applied changes as waiting until the next measurement.
fn settle_cache(done: &ApplyReport, settings: &SpotlightSettings) {
    if let Some(mut r) = cache_get() {
        report::settle(&mut r, done, settings);
        cache_set(&r);
    }
}

/// Measures again off the command's thread, then tells the page.
fn remeasure_later(app: AppHandle, settings: SpotlightSettings) {
    let spawned = std::thread::Builder::new()
        .name("spotlight-remeasure".into())
        .spawn(move || {
            if let Err(e) = remeasure(&settings) {
                eprintln!("yardmaster: spotlight measure: {e}");
            }
            changed(&app);
        });
    if let Err(e) = spawned {
        eprintln!("yardmaster: spotlight measure thread: {e}");
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// How many of Yardmaster's own measurements run right now.
static MEASURING: AtomicUsize = AtomicUsize::new(0);
/// Until when (ms since the epoch) samples are left out after a measurement.
static QUIET_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
/// How long after a measurement the sampler stays quiet (`mds` is still busy).
const QUIET_AFTER_MS: u64 = 90_000;

/// Whether a sample would only show Yardmaster's own measuring: one is running, or
/// one ended less than the quiet time ago (`until`).
fn quiet(now: u64, until: u64, measuring: usize) -> bool {
    measuring > 0 || now < until
}

/// How long samples are left out after an apply that changed the list. Spotlight
/// purges the folders just kept out (or re-imports the ones put back) then, which is
/// one-time work that must not count as "after".
const HOLD_AFTER_APPLY_MS: u64 = 30 * 60 * 1000;

/// The new hold end after an apply: `now` plus [`HOLD_AFTER_APPLY_MS`] when at least one
/// step succeeded (the list changed), never earlier than the hold already `current`.
fn hold_after_apply(now: u64, current: u64, done: &ApplyReport) -> u64 {
    if done.results.iter().any(|r| r.ok) {
        current.max(now.saturating_add(HOLD_AFTER_APPLY_MS))
    } else {
        current
    }
}

/// Extends the quiet hold after an apply ([`hold_after_apply`]).
fn hold_samples_after(done: &ApplyReport) {
    QUIET_UNTIL_MS.fetch_max(hold_after_apply(now_ms(), 0, done), Ordering::AcqRel);
}

/// Ends a measurement when dropped, on every path.
struct Measuring;

impl Measuring {
    fn start() -> Self {
        MEASURING.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for Measuring {
    fn drop(&mut self) {
        MEASURING.fetch_sub(1, Ordering::AcqRel);
        // fetch_max: a measurement never shortens the longer hold after an apply.
        QUIET_UNTIL_MS.fetch_max(now_ms() + QUIET_AFTER_MS, Ordering::AcqRel);
    }
}

/// Runs `f` as one of Yardmaster's own measurements: samples taken meanwhile and for
/// 90 s after are left out of the impact record.
fn quietly<T>(f: impl FnOnce() -> T) -> T {
    let _guard = Measuring::start();
    f()
}

fn data_dir() -> Result<PathBuf, String> {
    yardmaster_core::config::data_dir().ok_or_else(|| "no data folder".to_owned())
}

fn env() -> Result<Env, String> {
    Env::current().ok_or_else(|| "no home folder".to_owned())
}

fn settings(shared: &Shared) -> SpotlightSettings {
    shared.config().app.spotlight
}

/// What the page shows where Spotlight does not exist.
fn unsupported(settings: &SpotlightSettings) -> SpotlightReport {
    SpotlightReport {
        api: Api::Unsupported,
        enabled: settings.enabled,
        rows: Vec::new(),
        others: Vec::new(),
        lost: Vec::new(),
        potential: Potential::default(),
        checked_at_ms: now_ms(),
    }
}

/// Measures the page now (seconds on macOS: it runs many `mdfind`s). Blocking.
fn measure_now(settings: &SpotlightSettings) -> Result<SpotlightReport, String> {
    if !cfg!(target_os = "macos") {
        return Ok(unsupported(settings));
    }
    let dir = data_dir()?;
    quietly(|| report::measure(&dir, settings)).ok_or_else(|| "no home folder".to_owned())
}

/// The cache restated from `settings`, if there is one.
fn restated(settings: &SpotlightSettings) -> Option<SpotlightReport> {
    let mut r = cache_get()?;
    report::restate(&mut r, settings);
    Some(r)
}

/// The restated cache, or a fresh measurement (cached) when there is none. Blocking.
fn restated_or_measure(settings: &SpotlightSettings) -> Result<SpotlightReport, String> {
    if let Some(r) = restated(settings) {
        cache_set(&r);
        return Ok(r);
    }
    let r = measure_now(settings)?;
    cache_set(&r);
    Ok(r)
}

/// Measures again, caches, and returns it. Blocking.
fn remeasure(settings: &SpotlightSettings) -> Result<SpotlightReport, String> {
    let r = measure_now(settings)?;
    cache_set(&r);
    Ok(r)
}

fn changed(app: &AppHandle) {
    if let Err(e) = app.emit(EVENT_CHANGED, ()) {
        eprintln!("yardmaster: emit {EVENT_CHANGED} failed: {e}");
    }
}

/// The snake_case name of a refusal (`"top_folder"`), as the UI expects it.
fn forbidden_name(f: Forbidden) -> String {
    serde_json::to_value(f)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("{f:?}"))
}

/// Whether `path` is one of the `wanted` paths (compared without a trailing slash).
fn wanted(paths: &[String], path: &Path) -> bool {
    let p = path.to_string_lossy();
    paths.iter().any(|w| norm(w) == norm(&p))
}

/// Keeps only the steps whose folder is in `paths`.
fn keep_steps(plan: &mut Plan, paths: &[String]) {
    plan.steps.retain(|s| wanted(paths, &s.path));
}

/// The folders Yardmaster currently keeps out of the index.
fn excluded_folders(report: &SpotlightReport) -> Vec<PathBuf> {
    report
        .rows
        .iter()
        .filter(|r| r.status == Status::ExcludedByYardmaster)
        .map(|r| r.candidate.path.clone())
        .collect()
}

/// Start of the hour containing `ms`, in ms since the epoch.
fn hour_start_ms(ms: u64) -> u64 {
    ms - ms % HOUR_MS
}

/// Whether stored change counts (measured at `stored_at_ms`) are due again.
fn churn_due(stored_at_ms: u64, now: u64) -> bool {
    now.saturating_sub(stored_at_ms) > CHURN_MAX_AGE_MS
}

/// Runs `choices::choose` on a copy first so a refusal saves nothing, then on the real
/// settings. Returns the refusal, if any.
fn choose_checked(
    app: &AppHandle,
    shared: &Shared,
    report: &SpotlightReport,
    home: &Path,
    path: &str,
    on: bool,
) -> Result<Option<Forbidden>, String> {
    let mut probe = settings(shared);
    if let Err(f) = choices::choose(&mut probe, report, home, path, on) {
        return Ok(Some(f));
    }
    shared.update_config(app, |c| {
        // Same inputs as the probe, so the same outcome; a refusal cannot happen here.
        let _ = choices::choose(&mut c.app.spotlight, report, home, path, on);
    })?;
    Ok(None)
}

/// Measure the page (privacy list, counts, statuses). Takes a few seconds.
///
/// # Errors
///
/// A message when there is no home folder or the task fails.
#[tauri::command]
pub async fn spotlight_report(shared: SharedState<'_>) -> Result<SpotlightReport, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || remeasure(&settings(&shared))).await
}

/// The last measured page, restated from the settings; `None` before the first one.
///
/// # Errors
///
/// A message when the task fails.
#[tauri::command]
pub async fn spotlight_cached(shared: SharedState<'_>) -> Result<Option<SpotlightReport>, String> {
    Ok(restated(&settings(&shared)))
}

/// Turn the page on. When nothing is chosen yet, the recommended folders (indexed
/// catalog rows, `choices::recommended`) are chosen so the review sheet opens with
/// them; nothing is applied: the privacy list changes only from the user's apply.
///
/// # Errors
///
/// A message when the settings cannot be saved or measuring fails.
#[tauri::command]
pub async fn spotlight_enable(
    app: AppHandle,
    shared: SharedState<'_>,
) -> Result<SpotlightReport, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        let was = settings(&shared).enabled;
        shared.update_config(&app, |c| c.app.spotlight.enabled = true)?;
        if !was {
            if let Err(e) = impact::mark(&impact::file(&data_dir()?), true, now_ms()) {
                eprintln!("yardmaster: spotlight impact log: {e}");
            }
            if settings(&shared).chosen.is_empty() {
                let home = env()?.home;
                let current = restated_or_measure(&settings(&shared))?;
                shared.update_config(&app, |c| {
                    choices::preselect(&mut c.app.spotlight, &current, &home);
                })?;
            }
        }
        restated_or_measure(&settings(&shared))
    })
    .await
}

/// Choose (or unchoose) a folder to keep out. A refusal rejects with its snake_case name.
///
/// # Errors
///
/// The refusal's name (`top_folder`, ...), or a message when saving or measuring fails.
#[tauri::command]
pub async fn spotlight_choose(
    app: AppHandle,
    shared: SharedState<'_>,
    path: String,
    on: bool,
) -> Result<SpotlightReport, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        let home = env()?.home;
        let current = restated_or_measure(&settings(&shared))?;
        if let Some(f) = choose_checked(&app, &shared, &current, &home, &path, on)? {
            return Err(forbidden_name(f));
        }
        restated_or_measure(&settings(&shared))
    })
    .await
}

/// Choose (or unchoose) many folders at once, for a per-group switch. A path that is
/// refused is skipped silently; the rest are saved in one config update. Nothing is
/// applied to Spotlight's privacy list here (choices only): the user still applies
/// through the plan sheet.
///
/// # Errors
///
/// A message when there is no home folder, saving fails, or measuring fails.
#[tauri::command]
pub async fn spotlight_choose_many(
    app: AppHandle,
    shared: SharedState<'_>,
    paths: Vec<String>,
    on: bool,
) -> Result<SpotlightReport, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        let home = env()?.home;
        let current = restated_or_measure(&settings(&shared))?;
        let mut probe = settings(&shared);
        let kept: Vec<&String> = paths
            .iter()
            .filter(|p| choices::choose(&mut probe, &current, &home, p, on).is_ok())
            .collect();
        shared.update_config(&app, |c| {
            for p in &kept {
                // Same inputs as the probe, so the same outcome.
                let _ = choices::choose(&mut c.app.spotlight, &current, &home, p, on);
            }
        })?;
        restated_or_measure(&settings(&shared))
    })
    .await
}

/// Drop unapplied choices.
///
/// # Errors
///
/// A message when saving or measuring fails.
#[tauri::command]
pub async fn spotlight_discard(
    app: AppHandle,
    shared: SharedState<'_>,
) -> Result<SpotlightReport, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        let current = restated_or_measure(&settings(&shared))?;
        shared.update_config(&app, |c| choices::discard(&mut c.app.spotlight, &current))?;
        restated_or_measure(&settings(&shared))
    })
    .await
}

/// The dry run of applying the current choices. Writes nothing.
///
/// # Errors
///
/// A message when measuring fails.
#[tauri::command]
pub async fn spotlight_plan(shared: SharedState<'_>) -> Result<Plan, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || Ok(apply::plan(&restated_or_measure(&settings(&shared))?))).await
}

/// Apply the steps for `paths`, planned again from the last page restated from the
/// settings (apply re-checks every step against the live list and the record). Changes
/// Spotlight's privacy list, one entry at a time, each read back; the page is measured
/// again in the background and `spotlight://changed` follows.
///
/// # Errors
///
/// The list error's text when the list cannot be read, or a message when measuring fails.
#[tauri::command]
pub async fn spotlight_apply(
    app: AppHandle,
    shared: SharedState<'_>,
    paths: Vec<String>,
) -> Result<ApplyReport, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        let settings = settings(&shared);
        let mut plan = apply::plan(&restated_or_measure(&settings)?);
        keep_steps(&mut plan, &paths);
        let done = run_apply(&plan, &settings)?;
        settle_cache(&done, &settings);
        remeasure_later(app, settings);
        Ok(done)
    })
    .await
}

fn run_apply(plan: &Plan, settings: &SpotlightSettings) -> Result<ApplyReport, String> {
    let env = env()?;
    let data_dir = data_dir()?;
    let cx = Context {
        runner: &SystemRunner,
        home: &env.home,
        data_dir: &data_dir,
        settings,
    };
    let done = quietly(|| apply::apply(plan, &cx)).map_err(|e| e.to_string())?;
    hold_samples_after(&done);
    Ok(done)
}

/// The dry run of turning the page off: every entry Yardmaster recorded comes out.
///
/// # Errors
///
/// A message when the record cannot be read.
#[tauri::command]
pub async fn spotlight_plan_off(shared: SharedState<'_>) -> Result<Plan, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        let applied = spotlight::record::load(&spotlight::record::file(&data_dir()?))
            .map_err(|e| format!("record: {e}"))?;
        Ok(apply::plan_undo_recorded(
            &applied,
            restated(&settings(&shared)).as_ref(),
        ))
    })
    .await
}

/// Turn the page off: the setting first, then every entry Yardmaster added comes out.
///
/// # Errors
///
/// The list error's text, or a message when saving or measuring fails.
#[tauri::command]
pub async fn spotlight_apply_off(
    app: AppHandle,
    shared: SharedState<'_>,
) -> Result<ApplyReport, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        shared.update_config(&app, |c| c.app.spotlight.enabled = false)?;
        if let Err(e) = impact::mark(&impact::file(&data_dir()?), false, now_ms()) {
            eprintln!("yardmaster: spotlight impact log: {e}");
        }
        let settings = settings(&shared);
        // From the record, not a measurement: turning off must find every entry
        // Yardmaster added, and needs no `mdfind` (apply reads the live list itself).
        let applied = spotlight::record::load(&spotlight::record::file(&data_dir()?))
            .map_err(|e| format!("record: {e}"))?;
        if applied.entries.is_empty() {
            // Nothing of ours on the list: the switch is the whole change.
            if let Some(r) = restated(&settings) {
                cache_set(&r);
            }
            changed(&app);
            return Ok(ApplyReport {
                results: Vec::new(),
                forgotten: Vec::new(),
            });
        }
        let plan = apply::plan_undo_recorded(&applied, cache_get().as_ref());
        let done = run_apply(&plan, &settings)?;
        settle_cache(&done, &settings);
        remeasure_later(app, settings);
        Ok(done)
    })
    .await
}

/// What adding a folder by hand would mean. Writes nothing.
///
/// # Errors
///
/// A message when there is no home folder or measuring fails.
#[tauri::command]
pub async fn spotlight_preview_folder(
    shared: SharedState<'_>,
    input: String,
) -> Result<FolderPreview, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        let env = env()?;
        let current = restated_or_measure(&settings(&shared))?;
        Ok(quietly(|| {
            report::preview_folder(&SystemRunner, &env, &input, &current)
        }))
    })
    .await
}

/// The result of adding a folder by hand.
#[derive(Debug, Clone, Serialize)]
pub struct SpotlightAddResult {
    /// Why it was refused; `None` when it was added.
    pub refused: Option<Forbidden>,
    /// The page afterwards.
    pub report: SpotlightReport,
}

/// Add a folder by hand and choose it.
///
/// # Errors
///
/// A message when saving or measuring fails (a refusal is part of the result).
#[tauri::command]
pub async fn spotlight_add_folder(
    app: AppHandle,
    shared: SharedState<'_>,
    input: String,
) -> Result<SpotlightAddResult, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        let home = env()?.home;
        let current = restated_or_measure(&settings(&shared))?;
        if let Some(f) = choose_checked(&app, &shared, &current, &home, &input, true)? {
            return Ok(SpotlightAddResult {
                refused: Some(f),
                report: current,
            });
        }
        // The new row needs its count.
        Ok(SpotlightAddResult {
            refused: None,
            report: remeasure(&settings(&shared))?,
        })
    })
    .await
}

/// Remove a hand-added folder from the page and the choices.
///
/// # Errors
///
/// A message when saving or measuring fails.
#[tauri::command]
pub async fn spotlight_remove_folder(
    app: AppHandle,
    shared: SharedState<'_>,
    path: String,
) -> Result<SpotlightReport, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        let home = env()?.home;
        shared.update_config(&app, |c| {
            choices::forget(&mut c.app.spotlight, &home, &path);
        })?;
        remeasure(&settings(&shared))
    })
    .await
}

/// Spotlight's CPU per hour from powerlog, read at most every [`HISTORY_EVERY`];
/// `None` when it cannot be read (the impact box then uses the samples alone).
fn history(now: u64) -> Option<Vec<CpuHour>> {
    let mut held = HISTORY.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((at, hours)) = held.as_ref() {
        if at.elapsed() < HISTORY_EVERY {
            return hours.clone();
        }
    }
    let hours = powerlog::recent(&SystemRunner, now);
    *held = Some((Instant::now(), hours.clone()));
    hours
}

fn impact_now(range: ImpactRange) -> Result<Impact, String> {
    let latest = *LATEST.lock().unwrap_or_else(PoisonError::into_inner);
    let latest = latest.or_else(|| {
        let s = impact::sample(&SystemRunner)?;
        *LATEST.lock().unwrap_or_else(PoisonError::into_inner) = Some(s);
        Some(s)
    });
    let dir = data_dir()?;
    let mut lines = impact::load(&impact::file(&dir));
    // The hour still open counts too: it reaches the log only when it ends.
    if let Some(open) = RECORDER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(Recorder::open_line)
    {
        lines.push(open);
    }
    let now = now_ms();
    let history = history(now);
    let mut summary = impact::summarize(
        &lines,
        range,
        now,
        yardmaster_agents::usage::local_day_start_ms(now),
        latest,
        impact::logical_cores(),
        history.as_deref(),
    );
    let ours = spotlight::record::load(&spotlight::record::file(&dir)).unwrap_or_default();
    summary.changes_by_hour =
        impact::changes_by_hour(&impact::load_churn(&dir), &|p| ours.has(Path::new(p)));
    Ok(summary)
}

/// The impact box for the chosen range.
///
/// # Errors
///
/// A message when there is no data folder or the task fails.
#[tauri::command]
pub async fn spotlight_impact(shared: SharedState<'_>) -> Result<Impact, String> {
    let range = settings(&shared).impact_range;
    blocking(move || impact_now(range)).await
}

/// Save the impact box's range and return the box.
///
/// # Errors
///
/// A message when saving fails.
#[tauri::command]
pub async fn spotlight_set_range(
    app: AppHandle,
    shared: SharedState<'_>,
    range: ImpactRange,
) -> Result<Impact, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        shared.update_config(&app, |c| c.app.spotlight.impact_range = range)?;
        impact_now(range)
    })
    .await
}

/// Open System Settings → Spotlight.
///
/// # Errors
///
/// A message off macOS or when `open` fails.
#[tauri::command]
pub async fn open_spotlight_settings() -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("Spotlight settings exist on macOS only".to_owned());
    }
    blocking(|| {
        let status = Command::new("open")
            .arg(SETTINGS_URL)
            .status()
            .map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("open exited with {status}"))
        }
    })
    .await
}

/// The system folder picker for the Add folder sheet; `None` when it was cancelled.
/// The path only fills the sheet, which previews it like a typed one.
///
/// # Errors
///
/// A message when the picked item has no file path.
#[tauri::command]
pub async fn spotlight_pick_folder(
    app: AppHandle,
    title: String,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    blocking(move || {
        let Some(picked) = app.dialog().file().set_title(title).blocking_pick_folder() else {
            return Ok(None);
        };
        let path = picked.into_path().map_err(|e| e.to_string())?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await
}

/// Starts the sampler thread (macOS only; elsewhere nothing runs).
pub fn spawn(shared: Arc<Shared>) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let Ok(data_dir) = data_dir() else { return };
    let built = std::thread::Builder::new()
        .name("yardmaster-spotlight-sampler".into())
        .spawn(move || sampler(&shared, &data_dir));
    if let Err(e) = built {
        eprintln!("yardmaster: spotlight sampler did not start: {e}");
    }
}

/// Changes during the current hour in folders Yardmaster keeps out, recomputed at most
/// every ten minutes.
struct Skipped {
    at: Option<Instant>,
    hour: u64,
    value: u64,
}

impl Skipped {
    fn get(&mut self, folders: &[PathBuf], now: u64) -> u64 {
        let hour = hour_start_ms(now);
        let fresh = self
            .at
            .is_some_and(|t| t.elapsed() < SKIPPED_EVERY && self.hour == hour);
        if !fresh {
            let since = UNIX_EPOCH + Duration::from_millis(hour);
            self.value = folders
                .iter()
                .filter_map(|f| impact::changes_since(f, since, impact::CHURN_MAX_ENTRIES))
                .fold(0u64, u64::saturating_add);
            self.hour = hour;
            self.at = Some(Instant::now());
        }
        self.value
    }
}

/// Writes the open hour's readings to the log; called when the app quits.
pub fn flush_impact() {
    with_recorder(Recorder::flush);
}

/// Runs `f` on the shared recorder (when the sampler started one) and logs its error.
fn with_recorder(f: impl FnOnce(&mut Recorder) -> std::io::Result<()>) {
    let mut held = RECORDER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(r) = held.as_mut() {
        if let Err(e) = f(r) {
            eprintln!("yardmaster: spotlight impact log: {e}");
        }
    }
}

/// More wall time than awake time between two rounds than this means the Mac slept.
const SLEPT_MS: u64 = 30_000;

/// Whether the Mac slept between two sampler rounds: `wall_ms` of clock time passed
/// but only `awake_ms` of [`Instant`] time, which on macOS stops while the Mac sleeps.
/// A slow round (a folder walk) adds to both, so it is not mistaken for sleep. A sample
/// taken right after a sleep (or in a dark wake, which wakes the Mac for seconds)
/// shows waking up, not use.
fn slept(wall_ms: u64, awake_ms: u64) -> bool {
    wall_ms.saturating_sub(awake_ms) > SLEPT_MS
}

fn sampler(shared: &Shared, data_dir: &Path) {
    *RECORDER.lock().unwrap_or_else(PoisonError::into_inner) =
        Some(Recorder::new(impact::file(data_dir)));
    let mut skipped = Skipped {
        at: None,
        hour: 0,
        value: 0,
    };
    let mut prev_round: Option<(u64, Instant)> = None;
    loop {
        let round = (now_ms(), Instant::now());
        let woke = prev_round.is_some_and(|(wall, awake)| {
            let awake_ms =
                u64::try_from(round.1.duration_since(awake).as_millis()).unwrap_or(u64::MAX);
            slept(round.0.saturating_sub(wall), awake_ms)
        });
        prev_round = Some(round);
        let s = settings(shared);
        let folders = cache_get()
            .map(|r| excluded_folders(&r))
            .unwrap_or_default();
        let kept = s.enabled && !folders.is_empty();
        // The hour's readings so far go to the log as soon as the state changes, so
        // "before" keeps them through the hold after an apply.
        with_recorder(|r| r.close_if_changed(kept));
        let quiet_now = quiet(
            now_ms(),
            QUIET_UNTIL_MS.load(Ordering::Acquire),
            MEASURING.load(Ordering::Acquire),
        );
        if s.sample && !quiet_now && !woke {
            if let Some(sample) = impact::sample(&SystemRunner) {
                *LATEST.lock().unwrap_or_else(PoisonError::into_inner) = Some(sample);
                // Outside the recorder's lock: this may walk the folders.
                let extra = if folders.is_empty() {
                    0
                } else {
                    skipped.get(&folders, now_ms())
                };
                with_recorder(|r| r.push(sample, kept, extra));
            }
        }
        maybe_measure_churn(data_dir);
        std::thread::sleep(SAMPLE_EVERY);
    }
}

/// Measures how often each row's folder changes when the stored counts are old, on its
/// own thread, one at a time.
fn maybe_measure_churn(data_dir: &Path) {
    let Some(r) = cache_get() else { return };
    if !churn_due(impact::load_churn(data_dir).at_ms, now_ms()) {
        return;
    }
    if CHURN_RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let folders: Vec<PathBuf> = r
        .rows
        .iter()
        .map(|row| row.candidate.path.clone())
        .collect();
    let dir = data_dir.to_path_buf();
    let built = std::thread::Builder::new()
        .name("yardmaster-spotlight-churn".into())
        .spawn(move || {
            let churn = impact::measure_churn(&folders, now_ms());
            if let Err(e) = impact::save_churn(&dir, &churn) {
                eprintln!("yardmaster: spotlight churn: {e}");
            }
            CHURN_RUNNING.store(false, Ordering::Release);
        });
    if let Err(e) = built {
        CHURN_RUNNING.store(false, Ordering::Release);
        eprintln!("yardmaster: spotlight churn did not start: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yardmaster_space::spotlight::{Change, Step};

    fn plan_of(paths: &[&str]) -> Plan {
        // A `Plan` is only built by `apply::plan`, so make rows that wait for a change.
        use yardmaster_space::spotlight::{Candidate, Group, Row};
        let rows = paths
            .iter()
            .map(|p| Row {
                candidate: Candidate {
                    path: PathBuf::from(p),
                    group: Group::BuildOutput,
                    label: (*p).to_owned(),
                    writer: None,
                },
                status: Status::Indexed,
                indexed: Some(1),
                chosen: true,
                pending: Some(Change::Exclude),
                changes_24h: None,
            })
            .collect();
        let report = SpotlightReport {
            rows,
            ..unsupported(&SpotlightSettings::default())
        };
        apply::plan(&report)
    }

    #[test]
    fn keeps_only_requested_steps() {
        let mut plan = plan_of(&["/h/a/target", "/h/b/target"]);
        keep_steps(&mut plan, &["/h/b/target/".to_owned()]);
        let kept: Vec<&Step> = plan.steps.iter().collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].path, PathBuf::from("/h/b/target"));
        keep_steps(&mut plan, &[]);
        assert!(plan.steps.is_empty());
    }

    #[test]
    fn quiet_while_measuring_and_just_after() {
        assert!(quiet(1000, 0, 1));
        assert!(quiet(1000, 1001, 0));
        assert!(!quiet(1000, 1000, 0));
        assert!(!quiet(1000, 0, 0));
    }

    #[test]
    fn wall_time_beyond_awake_time_means_the_mac_slept() {
        // A normal round, and a slow one (a long folder walk): awake the whole time.
        assert!(!slept(61_000, 60_500));
        assert!(!slept(10 * 60_000, 10 * 60_000 - 200));
        // 17 minutes asleep, a minute awake.
        assert!(slept(18 * 60_000, 60_000));
        // A clock set back is no sleep.
        assert!(!slept(0, 60_000));
    }

    #[test]
    fn apply_holds_samples_for_half_an_hour() {
        use yardmaster_space::spotlight::apply::StepResult;
        let step = |ok| StepResult {
            path: PathBuf::from("/h/a"),
            change: Change::Exclude,
            ok,
            indexed_after: None,
            error: None,
        };
        let done = |oks: &[bool]| ApplyReport {
            results: oks.iter().map(|o| step(*o)).collect(),
            forgotten: Vec::new(),
        };
        assert_eq!(
            hold_after_apply(1000, 0, &done(&[false, true])),
            1000 + HOLD_AFTER_APPLY_MS
        );
        assert_eq!(hold_after_apply(1000, 5, &done(&[false])), 5);
        assert_eq!(hold_after_apply(1000, 0, &done(&[])), 0);
        // Never shortens a longer hold.
        let long = 1000 + 2 * HOLD_AFTER_APPLY_MS;
        assert_eq!(hold_after_apply(1000, long, &done(&[true])), long);
    }

    #[test]
    fn quietly_counts_and_sets_the_hold() {
        let before = MEASURING.load(Ordering::Acquire);
        let inside = quietly(|| MEASURING.load(Ordering::Acquire));
        assert!(inside > before);
        assert!(QUIET_UNTIL_MS.load(Ordering::Acquire) > now_ms());
    }

    #[test]
    fn refusals_use_snake_case_names() {
        assert_eq!(forbidden_name(Forbidden::TopFolder), "top_folder");
        assert_eq!(forbidden_name(Forbidden::NotAFolder), "not_a_folder");
    }

    #[test]
    fn hours_and_churn_age() {
        assert_eq!(hour_start_ms(3 * HOUR_MS + 1234), 3 * HOUR_MS);
        assert_eq!(hour_start_ms(0), 0);
        assert!(churn_due(0, CHURN_MAX_AGE_MS + 1));
        assert!(!churn_due(1000, 1000 + CHURN_MAX_AGE_MS));
        assert!(!churn_due(5000, 1000));
    }

    #[test]
    fn only_yardmasters_exclusions_count_as_skipped() {
        let mut plan_report = SpotlightReport {
            rows: Vec::new(),
            ..unsupported(&SpotlightSettings::default())
        };
        assert!(excluded_folders(&plan_report).is_empty());
        let p = plan_of(&["/h/a/target"]);
        assert_eq!(p.steps.len(), 1);
        plan_report.rows.clear();
        assert!(excluded_folders(&plan_report).is_empty());
    }

    #[test]
    fn unsupported_report_mirrors_the_switch() {
        let s = SpotlightSettings {
            enabled: true,
            ..SpotlightSettings::default()
        };
        let r = unsupported(&s);
        assert!(r.enabled);
        assert_eq!(r.api, Api::Unsupported);
        assert!(r.rows.is_empty());
    }
}
