//! Reclaim v2 state the commands share: the last dev-data scan and the last clean dry
//! run. A scan walks gigabytes, so it runs once and is reused: a view shows the cached
//! report at any age and measures an old one again in the background, and the user
//! can always ask again. One scan runs at a time; a caller that waited for a running
//! scan gets its result instead of starting another. Every move happens in
//! `yardmaster_space::clean_safely`; this module only keeps the plan so "Move to the
//! Trash" runs exactly what was shown.
//!
//! After a change on disk the report is not thrown away. A clean drops the items that
//! moved ([`SpaceCache::patch`]); a restore or an owner command only names the targets
//! it touched ([`SpaceCache::touch`]). Either way the free space is read again, and the
//! touched targets wait for a scan of just those ([`SpaceCache::refresh`]), merged into
//! the report. Until then [`SpaceCache::current`], which the background notices read,
//! gives nothing. A change Yardmaster cannot place (the folder settings, agent data)
//! still drops the report whole ([`SpaceCache::invalidate`]).
//!
//! Each new report is saved (`data_dir()/reclaim/last-scan.json`, see
//! `yardmaster_space::snapshot`) and loaded on the next start, so Reclaim opens with
//! the last sizes at once; a report from that file is never "current" until a scan of
//! this run replaced it.
//!
//! A view that got `scanning: true` (a background scan was running) learns that the
//! scan ended through [`EVENT_MEASURED`], which the app sends from the hook set with
//! [`SpaceCache::on_measured`]; nothing polls.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use yardmaster_agents::owner::{OwnerCommand, OwnerPlan};
use yardmaster_space::{
    scan, snapshot, CleanPlan, Cleaned, Disk, Env, ScanOptions, SpaceReport, Target,
};

/// A report older than this is measured again (in the background when a view asks).
pub const MAX_AGE_MS: u64 = 60 * 60 * 1000;

/// Event sent after every scan, finished or not; Reclaim's readouts reload (the cached
/// report is fresh then, so the reload does not scan).
pub const EVENT_MEASURED: &str = "reclaim://measured";

type Hook = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Inner {
    report: Mutex<Option<Arc<SpaceReport>>>,
    /// Held for the length of a scan, so scans never overlap.
    scan_lock: Mutex<()>,
    scanning: AtomicBool,
    /// True while a full scan (`get_with`) is running (not a partial `refresh`).
    full_scanning: AtomicBool,
    /// Monotonic counter incremented each time a full scan stores a new report, so
    /// `get_with(force: true)` never skips a rescan on same-ms calls or clock jumps.
    generation: AtomicU64,
    /// Set by a change Yardmaster cannot place: the cached report no longer matches
    /// the disk and is not shown again.
    stale: AtomicBool,
    /// Targets whose items changed on disk since they were measured: patched (or only
    /// named) and waiting for [`SpaceCache::refresh`].
    dirty: Mutex<BTreeSet<String>>,
    /// A background scan was handed to a thread and has not ended.
    queued: AtomicBool,
    /// The report came from the last run's file, not from a scan of this run.
    from_disk: AtomicBool,
    /// Where each new report is saved; nowhere when unset (tests).
    snapshot: OnceLock<PathBuf>,
    /// Keeps two saves from writing the same temporary file.
    save_lock: Mutex<()>,
    /// Called after every scan.
    measured: OnceLock<Hook>,
}

/// Clears the scanning flag and calls the hook when a scan ends, also when it
/// panicked, so a view never waits for a scan that is gone.
struct Scanning<'a>(&'a Inner);

impl Drop for Scanning<'_> {
    fn drop(&mut self) {
        self.0.full_scanning.store(false, Ordering::SeqCst);
        self.0.scanning.store(false, Ordering::SeqCst);
        if let Some(hook) = self.0.measured.get() {
            hook();
        }
    }
}

/// A background scan handed to a thread; the slot frees when it drops, also on a
/// panic.
pub struct Queued(Arc<Inner>);

impl Drop for Queued {
    fn drop(&mut self) {
        self.0.queued.store(false, Ordering::SeqCst);
    }
}

/// The cached scan. Managed Tauri state; cheap to clone into a blocking task.
#[derive(Clone, Default)]
pub struct SpaceCache(Arc<Inner>);

impl SpaceCache {
    /// The last report, however old, also one that no longer matches the disk.
    #[must_use]
    pub fn cached(&self) -> Option<Arc<SpaceReport>> {
        lock(&self.0.report).clone()
    }

    /// The last report while it still matches the disk (every change since measured
    /// again, no scan replacing it now), however old when it was measured in this run;
    /// one from the last run's file only while it is under an hour old (the disk may
    /// have changed while the app was closed). Background notices read this, never
    /// scan.
    #[must_use]
    pub fn current(&self) -> Option<Arc<SpaceReport>> {
        self.current_at(crate::poller::now_ms())
    }

    fn current_at(&self, now_ms: u64) -> Option<Arc<SpaceReport>> {
        if self.0.stale.load(Ordering::SeqCst)
            || self.is_scanning()
            || !lock(&self.0.dirty).is_empty()
        {
            return None;
        }
        let report = self.cached()?;
        let saved_and_old = self.0.from_disk.load(Ordering::SeqCst)
            && now_ms.saturating_sub(report.measured_at_ms) >= MAX_AGE_MS;
        (!saved_and_old).then_some(report)
    }

    /// The report a view shows: the cached one at any age while it matches the disk
    /// (patched after a clean counts), and whether it is an hour old and should be
    /// measured again in the background. `None` when there is none to show: the view
    /// scans.
    #[must_use]
    pub fn for_view(&self, now_ms: u64) -> Option<(Arc<SpaceReport>, bool)> {
        if self.0.stale.load(Ordering::SeqCst) {
            return None;
        }
        let report = self.cached()?;
        let old = now_ms.saturating_sub(report.measured_at_ms) >= MAX_AGE_MS;
        Some((report, old))
    }

    /// Whether a scan is running now.
    #[must_use]
    pub fn is_scanning(&self) -> bool {
        self.0.scanning.load(Ordering::SeqCst)
    }

    /// Whether the shown report is being measured: a scan runs, one is about to, or a
    /// change waits for its targets to be measured again. Views show "Measuring…" and
    /// reload on [`EVENT_MEASURED`].
    #[must_use]
    pub fn is_measuring(&self) -> bool {
        self.is_scanning()
            || self.0.queued.load(Ordering::SeqCst)
            || !lock(&self.0.dirty).is_empty()
    }

    /// Calls `hook` after every scan from now on (once set, it stays).
    pub fn on_measured(&self, hook: impl Fn() + Send + Sync + 'static) {
        let _ = self.0.measured.set(Box::new(hook));
    }

    /// Saves every new report to `path` from now on (once set, it stays).
    pub fn save_to(&self, path: PathBuf) {
        let _ = self.0.snapshot.set(path);
    }

    /// Takes the report the last run saved at `path` when nothing is cached yet; it is
    /// shown at once and measured again soon. Returns whether one was loaded.
    pub fn load_saved(&self, path: &Path, catalog: &[Target]) -> bool {
        let Some(report) = snapshot::load(path, catalog) else {
            return false;
        };
        let mut slot = lock(&self.0.report);
        if slot.is_some() {
            return false;
        }
        *slot = Some(Arc::new(report));
        self.0.from_disk.store(true, Ordering::SeqCst);
        true
    }

    /// When the report on hand was measured, Unix ms; `None` when there is none or it
    /// no longer matches the disk.
    #[must_use]
    pub fn measured_at_ms(&self) -> Option<u64> {
        if self.0.stale.load(Ordering::SeqCst) {
            return None;
        }
        self.cached().map(|r| r.measured_at_ms)
    }

    /// Marks the cached report out of date; the next [`Self::get`] scans again.
    pub fn invalidate(&self) {
        self.0.stale.store(true, Ordering::SeqCst);
    }

    /// Claims the one slot for a background scan; `None` while one is queued or
    /// running already. Hold the guard for the length of the scan.
    #[must_use]
    pub fn queue(&self) -> Option<Queued> {
        self.0
            .queued
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Queued(Arc::clone(&self.0)))
    }

    /// After a clean: drops the items that moved from the cached report, sets the free
    /// space read just now, and marks their targets for [`Self::refresh`].
    pub fn patch(&self, moved: &[Cleaned], disk: Option<&Disk>) {
        {
            let mut slot = lock(&self.0.report);
            if let Some(report) = slot.as_ref() {
                let mut patched = SpaceReport::clone(report);
                patched.drop_moved(
                    moved
                        .iter()
                        .map(|m| (m.target.as_str(), m.paths.as_slice())),
                );
                if let Some(d) = disk {
                    patched.disk = Some(d.clone());
                }
                *slot = Some(Arc::new(patched));
            }
        }
        self.mark(moved.iter().map(|m| m.target.clone()));
        self.save();
    }

    /// After a restore or an owner command: sets the free space read just now and
    /// marks `targets` for [`Self::refresh`] (what came back or went is only known once
    /// they are measured).
    pub fn touch(&self, targets: impl IntoIterator<Item = String>, disk: Option<&Disk>) {
        if let Some(d) = disk {
            let mut slot = lock(&self.0.report);
            if let Some(report) = slot.as_ref() {
                let mut patched = SpaceReport::clone(report);
                patched.disk = Some(d.clone());
                *slot = Some(Arc::new(patched));
            }
        }
        self.mark(targets);
    }

    fn mark(&self, targets: impl IntoIterator<Item = String>) {
        lock(&self.0.dirty).extend(targets);
    }

    /// Measures the targets a change touched (blocking) and merges them into the cached
    /// report. Does nothing when none waits; when there is no report to merge into (or
    /// it was dropped whole), the next view scans everything anyway. A target changed
    /// again while this scan ran keeps its patched state and waits for the next call.
    /// Returns whether it scanned.
    pub fn refresh(&self, env: &Env, targets: &[Target], threads: usize) -> bool {
        let _scan = lock(&self.0.scan_lock);
        let ids: Vec<String> = std::mem::take(&mut *lock(&self.0.dirty))
            .into_iter()
            .collect();
        if ids.is_empty() || self.cached().is_none() || self.0.stale.load(Ordering::SeqCst) {
            return false;
        }
        self.0.scanning.store(true, Ordering::SeqCst);
        let _done = Scanning(&self.0);
        let options = ScanOptions {
            only: Some(ids.clone()),
            threads,
        };
        let fresh = scan(targets, env, &options);
        let again = lock(&self.0.dirty).clone();
        let ids: Vec<String> = ids.into_iter().filter(|id| !again.contains(id)).collect();
        {
            let mut slot = lock(&self.0.report);
            if self.0.stale.load(Ordering::SeqCst) {
                return true;
            }
            if let Some(base) = slot.as_ref() {
                *slot = Some(Arc::new(base.merged(&ids, fresh, targets)));
            }
        }
        self.save();
        true
    }

    /// The cached report when it is fresh and `force` is off; otherwise a new scan of
    /// `targets` (blocking). `now_ms` is when the caller asked: a scan that started
    /// after that, finished while this call waited for the lock, is returned as is, and
    /// so is a scan that was already running when the caller asked (Measure again while
    /// the background scan runs waits for it instead of measuring twice).
    pub fn get(&self, env: &Env, targets: &[Target], force: bool, now_ms: u64) -> Arc<SpaceReport> {
        self.get_with(env, targets, force, now_ms, 0)
    }

    /// [`Self::get`] with at most `threads` walker threads for a new scan (0: the
    /// default for this machine). The background worker scans with few.
    pub fn get_with(
        &self,
        env: &Env,
        targets: &[Target],
        force: bool,
        now_ms: u64,
        threads: usize,
    ) -> Arc<SpaceReport> {
        if !force {
            if let Some(report) = self.fresh(now_ms) {
                return report;
            }
        }
        let seen_gen = self.0.generation.load(Ordering::SeqCst);
        let was_full_scanning = self.0.full_scanning.load(Ordering::SeqCst);
        let _scan = lock(&self.0.scan_lock);
        if let Some(report) = self.cached() {
            let stale = self.0.stale.load(Ordering::SeqCst);
            let current_gen = self.0.generation.load(Ordering::SeqCst);
            let completed_while_waiting = current_gen != seen_gen;
            let finished_just_before_lock =
                was_full_scanning && !self.0.from_disk.load(Ordering::SeqCst);
            if !stale && (completed_while_waiting || finished_just_before_lock) {
                return report;
            }
            if !force && !stale && now_ms.saturating_sub(report.measured_at_ms) < MAX_AGE_MS {
                return report;
            }
        }
        self.0.full_scanning.store(true, Ordering::SeqCst);
        self.0.scanning.store(true, Ordering::SeqCst);
        let _done = Scanning(&self.0);
        self.0.stale.store(false, Ordering::SeqCst);
        // Everything is measured now; a change made while this scan runs marks its
        // targets again and is measured after it.
        lock(&self.0.dirty).clear();
        let options = ScanOptions {
            only: None,
            threads,
        };
        let report = Arc::new(scan(targets, env, &options));
        *lock(&self.0.report) = Some(Arc::clone(&report));
        self.0.from_disk.store(false, Ordering::SeqCst);
        self.0.generation.fetch_add(1, Ordering::SeqCst);
        self.save();
        report
    }

    fn fresh(&self, now_ms: u64) -> Option<Arc<SpaceReport>> {
        if self.0.stale.load(Ordering::SeqCst) {
            return None;
        }
        self.cached()
            .filter(|r| now_ms.saturating_sub(r.measured_at_ms) < MAX_AGE_MS)
    }

    /// Writes the cached report to the file set with [`Self::save_to`], if any.
    fn save(&self) {
        let Some(path) = self.0.snapshot.get() else {
            return;
        };
        let _one = lock(&self.0.save_lock);
        let Some(report) = self.cached() else {
            return;
        };
        if let Err(e) = snapshot::save(path, &report) {
            eprintln!("yardmaster: reclaim last scan: {e}");
        }
    }
}

/// The last clean dry run and its id, kept until it is run or replaced. Managed Tauri
/// state.
pub type PendingClean = crate::util::PendingSlot<CleanPlan>;

/// The last dry run of each owner command, kept until it is run or replaced, so Run
/// runs the command and list the user saw. One slot per command: previewing pnpm does
/// not drop the simulator preview. Managed Tauri state.
#[derive(Default)]
pub struct PendingOwner(Mutex<HashMap<OwnerCommand, OwnerPlan>>);

impl PendingOwner {
    /// Keeps `plan` as its command's preview, replacing an older one.
    pub fn put(&self, plan: OwnerPlan) {
        lock(&self.0).insert(plan.command(), plan);
    }

    /// The kept plan whose id is `id`; it is then gone (a second click finds nothing
    /// while it runs). Any other id leaves every plan.
    pub fn take(&self, id: u64) -> Option<OwnerPlan> {
        let mut slots = lock(&self.0);
        let command = slots
            .iter()
            .find(|(_, p)| p.planned_at_ms() == id)
            .map(|(c, _)| *c)?;
        slots.remove(&command)
    }

    /// Keeps a plan that was refused without running, so Run works again once the
    /// reason is gone; a newer preview of the same command wins.
    pub fn put_back(&self, plan: OwnerPlan) {
        lock(&self.0).entry(plan.command()).or_insert(plan);
    }
}

/// A poisoned lock still holds a usable value (a scan that panicked left nothing half
/// written: the report is replaced whole).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yardmaster_space::Os;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ym-space-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reuses_a_fresh_report_and_scans_again_when_forced_or_stale() {
        let home = temp("reuse");
        let env = Env::new(&home, Os::Mac, &[]);
        let targets = yardmaster_space::catalog(&env);
        let cache = SpaceCache::default();
        assert!(cache.cached().is_none());

        let first = cache.get(&env, &targets, false, 0);
        let again = cache.get(&env, &targets, false, first.measured_at_ms + 1000);
        assert!(Arc::ptr_eq(&first, &again), "fresh report reused");

        let later = first.measured_at_ms + MAX_AGE_MS + 1;
        let old = cache.get(&env, &targets, false, later);
        assert!(
            !Arc::ptr_eq(&first, &old),
            "an hour-old report is measured again"
        );

        cache.invalidate();
        let after_clean = cache.get(&env, &targets, false, 0);
        assert!(!Arc::ptr_eq(&old, &after_clean), "stale after a clean");
        assert!(!cache.is_scanning());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn measure_again_during_a_running_scan_takes_that_scan() {
        let home = temp("running");
        let env = Env::new(&home, Os::Mac, &[]);
        let targets = yardmaster_space::catalog(&env);
        let cache = SpaceCache::default();
        let calls = Arc::new(AtomicU64::new(0));
        let seen = Arc::clone(&calls);
        cache.on_measured(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        });

        let first = cache.get(&env, &targets, false, 0);
        assert!(!cache.is_scanning(), "the flag clears when the scan ends");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "the hook runs after a scan"
        );

        // As if `first` were still running when Measure again was clicked: the click
        // waits for it and takes its result instead of measuring twice.
        cache.0.full_scanning.store(true, Ordering::SeqCst);
        cache.0.scanning.store(true, Ordering::SeqCst);
        let clicked = cache.get(&env, &targets, true, first.measured_at_ms + 5000);
        assert!(Arc::ptr_eq(&first, &clicked));
        assert_eq!(calls.load(Ordering::SeqCst), 1, "no second scan");

        // Not running: a forced call measures again, even on the exact same ms or if the
        // wall clock moved backwards.
        cache.0.full_scanning.store(false, Ordering::SeqCst);
        cache.0.scanning.store(false, Ordering::SeqCst);
        let again = cache.get(&env, &targets, true, first.measured_at_ms);
        assert!(!Arc::ptr_eq(&first, &again));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let backwards = cache.get(
            &env,
            &targets,
            true,
            again.measured_at_ms.saturating_sub(10_000),
        );
        assert!(!Arc::ptr_eq(&again, &backwards));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        std::fs::remove_dir_all(&home).unwrap();
    }

    fn write(path: &std::path::Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![1u8; bytes]).unwrap();
    }

    fn npm_items(report: &SpaceReport) -> Vec<PathBuf> {
        report
            .targets
            .iter()
            .find(|t| t.id == "npm-cache")
            .map(|t| t.items.iter().map(|i| i.paths[0].clone()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn a_clean_patches_the_report_and_a_refresh_measures_only_what_it_touched() {
        let home = temp("patch");
        write(&home.join(".npm/_cacache/content-v2/f"), 50_000);
        let env = Env::new(&home, Os::Mac, &[]);
        let targets = yardmaster_space::catalog(&env);
        let cache = SpaceCache::default();
        let calls = Arc::new(AtomicU64::new(0));
        let seen = Arc::clone(&calls);
        cache.on_measured(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        });
        let first = cache.get(&env, &targets, false, 0);
        let items = npm_items(&first);
        assert!(!items.is_empty(), "npm cache found");
        assert!(cache.current().is_some());

        // As run_clean does after `clean_safely` moved the first item.
        let moved = vec![Cleaned {
            target: "npm-cache".to_owned(),
            label: "x".to_owned(),
            paths: vec![items[0].clone()],
            bytes: 1,
        }];
        cache.patch(&moved, None);
        let patched = cache.cached().unwrap();
        assert!(
            !npm_items(&patched).contains(&items[0]),
            "moved item dropped"
        );
        assert_eq!(patched.measured_at_ms, first.measured_at_ms);
        assert!(
            cache.current().is_none(),
            "not current until measured again"
        );
        assert!(cache.is_measuring());
        let (shown, old) = cache.for_view(first.measured_at_ms + 1).unwrap();
        assert!(
            Arc::ptr_eq(&shown, &patched),
            "views show the patched report"
        );
        assert!(!old);

        assert!(cache.refresh(&env, &targets, 1));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "the hook runs after a refresh"
        );
        assert!(cache.current().is_some());
        assert!(!cache.is_measuring());
        assert!(!cache.refresh(&env, &targets, 1), "nothing waits");

        cache.invalidate();
        assert!(cache.for_view(0).is_none(), "a dropped report is not shown");
        assert!(cache.current().is_none());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn the_last_scan_is_saved_and_shown_on_the_next_start_but_never_current() {
        let home = temp("saved");
        write(&home.join(".npm/_cacache/content-v2/f"), 50_000);
        let env = Env::new(&home, Os::Mac, &[]);
        let targets = yardmaster_space::catalog(&env);
        let file = home.join("state/reclaim/last-scan.json");

        let before = SpaceCache::default();
        before.save_to(file.clone());
        let first = before.get(&env, &targets, false, 0);
        assert!(file.is_file());

        let after = SpaceCache::default();
        assert!(after.load_saved(&file, &targets));
        assert!(
            !after.load_saved(&file, &targets),
            "only into an empty cache"
        );
        let (shown, old) = after.for_view(first.measured_at_ms + 1).unwrap();
        assert_eq!(*shown, *first);
        assert!(!old);
        let hour = first.measured_at_ms + MAX_AGE_MS;
        assert!(
            after.for_view(hour).unwrap().1,
            "an hour old: measured again"
        );
        assert!(after.current_at(first.measured_at_ms + 1).is_some());
        assert!(
            after.current_at(hour).is_none(),
            "notices do not trust an hour-old saved report"
        );

        let scanned = after.get(&env, &targets, true, first.measured_at_ms + 1);
        assert!(after
            .current_at(hour)
            .is_some_and(|r| Arc::ptr_eq(&r, &scanned)));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn one_background_scan_at_a_time() {
        let cache = SpaceCache::default();
        let slot = cache.queue().expect("free");
        assert!(cache.queue().is_none());
        assert!(cache.is_measuring());
        drop(slot);
        assert!(cache.queue().is_some());
    }

    #[test]
    fn a_pending_plan_is_taken_once_and_only_by_its_id() {
        let home = temp("pending");
        let env = Env::new(&home, Os::Mac, &[]);
        let targets = yardmaster_space::catalog(&env);
        let plan = yardmaster_space::plan_clean(
            &targets,
            &env,
            &yardmaster_space::Selection::Safe { targets: None },
        );
        let pending = PendingClean::default();
        pending.store(7, plan);
        assert!(pending.take(8).is_none());
        assert!(pending.take(7).is_some());
        assert!(pending.take(7).is_none());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
