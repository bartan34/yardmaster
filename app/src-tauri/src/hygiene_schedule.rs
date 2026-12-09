//! The scheduled Hygiene secret scan: off by default; Settings → Hygiene picks every
//! 6 h, daily, or weekly.
//!
//! One worker thread wakes every minute and runs a full scan (every agent's sessions
//! and the config files the inventory lists) when the interval has passed since the
//! last full scan on record, scheduled or clicked. The record (`yardmaster_agents::
//! hygiene::scans`, under `data_dir()/hygiene/`) carries that time across restarts, so
//! opening the app never rescans at once. The worker waits a few minutes after launch,
//! scans with two threads, and skips a pass while another full scan runs.
//!
//! A scheduled run that finds high-confidence credentials the record had not seen
//! before sends one notification when the user allows it: a count, never the
//! credential, its preview, or a path.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter};
use yardmaster_agents::hygiene::{scans, ScanLog, ScanRun, SecretOptions, SecretReport};
use yardmaster_agents::Session;
use yardmaster_core::config::AppSettings;

use crate::hygiene_view::{self, ScanStatus};
use crate::poller::{self, now_ms, Notice, Shared};

/// Event carrying a [`ScanStatus`] when a scheduled scan starts and when it ends.
pub const EVENT_SCAN: &str = "hygiene://scan";
/// How often the worker checks whether a scan is due.
const TICK: Duration = Duration::from_secs(60);
/// Nothing runs this soon after launch: the app and the machine settle first.
const STARTUP_DELAY: Duration = Duration::from_secs(3 * 60);
/// Worker threads for a scheduled scan (a click uses the machine's parallelism).
const BACKGROUND_THREADS: usize = 2;

/// Full scans running now, scheduled or clicked.
static RUNNING: AtomicUsize = AtomicUsize::new(0);

/// Marks a full scan as running until dropped.
#[derive(Debug)]
pub struct Running(());

impl Running {
    /// Count one more full scan.
    #[must_use]
    pub fn begin() -> Self {
        RUNNING.fetch_add(1, Ordering::SeqCst);
        Self(())
    }

    /// Atomically claim the single-flight slot when no full scan is running (`0 -> 1`).
    /// Returns `None` if another full scan is already in progress.
    #[must_use]
    pub fn try_begin() -> Option<Self> {
        RUNNING
            .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self(()))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// True while a full scan runs.
#[must_use]
pub fn is_running() -> bool {
    RUNNING.load(Ordering::SeqCst) > 0
}

/// Scan `sessions` and the config files the inventory lists, with at most `threads`
/// workers (`0`: the machine's parallelism). Returns the report and how long it took.
#[must_use]
pub fn scan(sessions: &[Session], threads: usize) -> (SecretReport, u64) {
    let files = yardmaster_agents::inventory_for(sessions)
        .map(|inv| inv.sources.iter().map(|s| s.path.clone()).collect())
        .unwrap_or_default();
    let started = Instant::now();
    let report =
        yardmaster_agents::hygiene::scan_secrets(sessions, &SecretOptions { files, threads });
    let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    (report, ms)
}

/// Start the worker. Returns immediately.
pub fn spawn(app: AppHandle, shared: Arc<Shared>) {
    let builder = thread::Builder::new().name("yardmaster-hygiene-scan".into());
    if let Err(e) = builder.spawn(move || run(&app, &shared)) {
        eprintln!("yardmaster: could not start the hygiene scan worker: {e}");
    }
}

/// True when a scheduled scan is due at `now_ms`: never while off, at once when no
/// full scan is on record, else once `interval_secs` has passed since the last one.
/// A last scan dated in the future (the clock moved back) counts as due.
fn due(last_ms: Option<u64>, interval_secs: Option<u64>, now_ms: u64) -> bool {
    let Some(secs) = interval_secs else {
        return false;
    };
    last_ms.is_none_or(|last| last > now_ms || now_ms - last >= secs.saturating_mul(1000))
}

/// The notification for a scheduled run, when the user wants one and it found
/// high-confidence credentials it had not seen before. Medium ones only get the
/// "New" mark in the view.
fn notice(run: &ScanRun, settings: &AppSettings) -> Option<Notice> {
    let n = run.new_high();
    if !settings.notify_hygiene || !run.scheduled || n == 0 {
        return None;
    }
    Some(Notice {
        title: if n == 1 {
            "Hygiene: 1 new credential found".to_owned()
        } else {
            format!("Hygiene: {n} new credentials found")
        },
        body: "In agent transcripts or config files. Open Yardmaster → Hygiene to review."
            .to_owned(),
    })
}

fn run(app: &AppHandle, shared: &Shared) {
    thread::sleep(STARTUP_DELAY);
    // When the record cannot be written, the attempt still counts: no rescan every
    // minute.
    let mut attempted: Option<u64> = None;
    loop {
        tick(app, shared, &mut attempted);
        thread::sleep(TICK);
    }
}

/// One check: scan, record, notify when due.
fn tick(app: &AppHandle, shared: &Shared, attempted: &mut Option<u64>) {
    let settings = shared.config().app;
    let Some(data_dir) = yardmaster_core::config::data_dir() else {
        return;
    };
    let interval = settings.hygiene_scan.seconds();
    if interval.is_none() || is_running() {
        return;
    }
    let before = ScanLog::load(&data_dir);
    let last = before.latest().map(|r| r.at_ms).max(*attempted);
    if !due(last, interval, now_ms()) {
        return;
    }
    let Some(running) = Running::try_begin() else {
        return;
    };
    *attempted = Some(now_ms());
    emit_status(app, &before, &settings);
    let sessions = yardmaster_agents::scan_all().sessions;
    let (report, ms) = scan(&sessions, BACKGROUND_THREADS);
    let entry = ScanRun::from_report(&report, now_ms(), ms, true);
    let recorded = scans::record(&data_dir, entry);
    drop(running);
    let log = match recorded {
        Ok(log) => log,
        Err(e) => {
            eprintln!("yardmaster: hygiene scan record: {e}");
            emit_status(app, &before, &settings);
            return;
        }
    };
    // The settings may have changed during the scan; the toggle in force now decides.
    let settings = shared.config().app;
    if let Some(n) = log.latest().and_then(|r| notice(r, &settings)) {
        poller::notify(app, &n);
    }
    emit_status(app, &log, &settings);
}

fn emit_status(app: &AppHandle, log: &ScanLog, settings: &AppSettings) {
    let status = hygiene_view::scan_status(log, settings.hygiene_scan, is_running(), now_ms());
    if let Err(e) = app.emit(EVENT_SCAN, status) {
        eprintln!("yardmaster: emit {EVENT_SCAN} failed: {e}");
    }
}

/// The scan record's status for the Hygiene view now.
#[must_use]
pub fn status(settings: &AppSettings) -> ScanStatus {
    let log = yardmaster_core::config::data_dir()
        .map(|d| ScanLog::load(&d))
        .unwrap_or_default();
    hygiene_view::scan_status(&log, settings.hygiene_scan, is_running(), now_ms())
}

#[cfg(test)]
mod tests {
    use super::*;
    use yardmaster_agents::hygiene::{Confidence, ScannedGroup, SecretKind};
    use yardmaster_core::HygieneScan;

    const HOUR_MS: u64 = 60 * 60 * 1000;

    #[test]
    fn off_never_runs_and_a_first_scan_is_due_at_once() {
        assert!(!due(None, None, 10 * HOUR_MS));
        assert!(!due(Some(0), HygieneScan::Off.seconds(), 1000 * HOUR_MS));
        assert!(due(None, HygieneScan::Daily.seconds(), 10 * HOUR_MS));
    }

    #[test]
    fn a_scan_waits_for_its_interval_from_the_last_full_scan() {
        let six = HygieneScan::SixHours.seconds();
        let last = 100 * HOUR_MS;
        assert!(!due(Some(last), six, last + HOUR_MS));
        assert!(!due(Some(last), six, last + 6 * HOUR_MS - 1));
        assert!(due(Some(last), six, last + 6 * HOUR_MS));
        let weekly = HygieneScan::Weekly.seconds();
        assert!(!due(Some(last), weekly, last + 6 * 24 * HOUR_MS));
        assert!(due(Some(last), weekly, last + 7 * 24 * HOUR_MS));
        // A record from the future (clock moved back): scan rather than wait.
        assert!(due(Some(last), six, last - HOUR_MS));
    }

    #[test]
    fn running_counts_every_full_scan_until_dropped() {
        assert!(!is_running());
        let first = Running::try_begin().expect("idle: single-flight succeeds");
        assert!(is_running());
        assert!(
            Running::try_begin().is_none(),
            "single-flight refuses concurrent scheduled scan"
        );
        let manual = Running::begin();
        drop(first);
        assert!(is_running());
        assert!(
            Running::try_begin().is_none(),
            "single-flight refuses while manual scan runs"
        );
        drop(manual);
        assert!(!is_running());
        let again = Running::try_begin().expect("free again");
        drop(again);
        assert!(!is_running());
    }

    fn group(fp: &str, confidence: Confidence) -> ScannedGroup {
        ScannedGroup {
            fingerprint: fp.to_owned(),
            kind: SecretKind::KnownToken,
            confidence,
            label: "GitHub token".to_owned(),
        }
    }

    #[test]
    fn only_new_high_confidence_finds_of_a_scheduled_run_notify() {
        let on = AppSettings {
            notify_hygiene: true,
            ..AppSettings::default()
        };
        let mut log = ScanLog::default();
        let old = group("aaaaaaaaaaaa", Confidence::High);
        let high = group("bbbbbbbbbbbb", Confidence::High);
        let medium = group("cccccccccccc", Confidence::Medium);
        let run = |at: u64, scheduled: bool, groups: &[ScannedGroup]| ScanRun {
            at_ms: at,
            scheduled,
            groups: groups.to_vec(),
            ..ScanRun::default()
        };

        // The baseline: old findings never notify.
        let first = log.record(run(HOUR_MS, true, std::slice::from_ref(&old)));
        assert!(notice(first, &on).is_none());

        // Only a medium one is new: no notice.
        let second = log.record(run(2 * HOUR_MS, true, &[old.clone(), medium.clone()]));
        assert!(notice(second, &on).is_none());

        // A new high one: one notice with a count and no credential text.
        let third = log
            .record(run(
                3 * HOUR_MS,
                true,
                &[old.clone(), medium.clone(), high.clone()],
            ))
            .clone();
        let n = notice(&third, &on).expect("a notice");
        assert_eq!(n.title, "Hygiene: 1 new credential found");
        assert!(!n.body.contains("bbbbbbbbbbbb") && !n.title.contains("GitHub"));

        // Off, or a click (the user is looking already): no notice.
        let off = AppSettings {
            notify_hygiene: false,
            ..AppSettings::default()
        };
        assert!(notice(&third, &off).is_none());
        let clicked = ScanRun {
            scheduled: false,
            ..third.clone()
        };
        assert!(notice(&clicked, &on).is_none());

        // Seen before: the next scheduled run stays quiet.
        let fourth = log.record(run(4 * HOUR_MS, true, &[old, medium, high]));
        assert!(notice(fourth, &on).is_none());
    }
}
