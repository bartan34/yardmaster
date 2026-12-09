//! The record of full secret scans: when each ran, what it counted, and which
//! credentials it saw for the first time.
//!
//! Kept by the app in Yardmaster's own data folder (`data_dir()/hygiene/scans.json`,
//! owner-only on Unix, replaced atomically), never in a vendor folder. A scan of one
//! agent's sessions is not recorded: it would make every other agent's findings look
//! new on the next full scan.
//!
//! What is stored is what a [`SecretReport`] already exposes about a group, minus its
//! places: the fingerprint (a short non-cryptographic hash, for grouping), the kind,
//! the confidence, and the label (`GitHub token`, a key name). Never a value, never a
//! preview, never a file path.
//!
//! "New" means a fingerprint this record had not seen before. The first scan on record
//! is the baseline: nothing in it is new, so turning the schedule on does not announce
//! every old finding at once.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use super::{Confidence, SecretKind, SecretReport};

/// Runs kept, oldest dropped first.
pub const MAX_RUNS: usize = 20;
/// A fingerprint no scan has seen for this long is forgotten: should it come back, it
/// counts as new again.
const FORGET_AFTER_MS: u64 = 90 * 24 * 60 * 60 * 1000;
/// A record larger than this is treated as broken and started afresh.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Folder under the data directory.
const DIR: &str = "hygiene";
/// The record's file name.
const FILE: &str = "scans.json";

/// One read-modify-write of the record at a time in this process (a scheduled scan and
/// a click may finish together). Other processes only read it.
static LOCK: Mutex<()> = Mutex::new(());

/// A credential as the record keeps it: no value, no places.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScannedGroup {
    /// The group's fingerprint ([`super::SecretGroup::fingerprint`]).
    pub fingerprint: String,
    /// What kind.
    pub kind: SecretKind,
    /// How sure.
    pub confidence: Confidence,
    /// `GitHub token`, the key name, …
    pub label: String,
}

/// One full scan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanRun {
    /// When it finished, milliseconds since the Unix epoch.
    pub at_ms: u64,
    /// How long it took.
    pub duration_ms: u64,
    /// Started by the schedule rather than a click.
    pub scheduled: bool,
    /// Files looked at.
    pub files_scanned: u64,
    /// Bytes read.
    pub bytes: u64,
    /// Groups with high confidence.
    pub high: u32,
    /// Groups with medium confidence.
    pub medium: u32,
    /// Groups whose fingerprint the record had not seen before this run; empty for the
    /// first run on record.
    pub new: Vec<ScannedGroup>,
    /// Every group found. Kept for the latest run only; older runs keep the counts.
    pub groups: Vec<ScannedGroup>,
}

impl ScanRun {
    /// The record entry for `report`, finished at `at_ms` after `duration_ms`. `new`
    /// is filled in by [`ScanLog::record`].
    #[must_use]
    pub fn from_report(
        report: &SecretReport,
        at_ms: u64,
        duration_ms: u64,
        scheduled: bool,
    ) -> Self {
        let count = |c: Confidence| {
            let n = report.groups.iter().filter(|g| g.confidence == c).count();
            u32::try_from(n).unwrap_or(u32::MAX)
        };
        Self {
            at_ms,
            duration_ms,
            scheduled,
            files_scanned: u64::try_from(report.files_scanned).unwrap_or(u64::MAX),
            bytes: report.bytes,
            high: count(Confidence::High),
            medium: count(Confidence::Medium),
            new: Vec::new(),
            groups: report
                .groups
                .iter()
                .map(|g| ScannedGroup {
                    fingerprint: g.fingerprint.clone(),
                    kind: g.kind,
                    confidence: g.confidence,
                    label: g.label.clone(),
                })
                .collect(),
        }
    }

    /// Distinct new fingerprints with high confidence: what a notification counts.
    #[must_use]
    pub fn new_high(&self) -> usize {
        self.new
            .iter()
            .filter(|g| g.confidence == Confidence::High)
            .map(|g| g.fingerprint.as_str())
            .collect::<BTreeSet<_>>()
            .len()
    }
}

/// When a fingerprint was first and last seen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    /// First scan that found it.
    pub first_ms: u64,
    /// Latest scan that found it.
    pub last_ms: u64,
}

/// The record: recent runs and every fingerprint seen lately.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanLog {
    /// Oldest first, at most [`MAX_RUNS`].
    pub runs: Vec<ScanRun>,
    /// Fingerprint → when it was first and last seen.
    pub known: BTreeMap<String, Seen>,
}

impl ScanLog {
    /// Where the record lives under `data_dir`.
    #[must_use]
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(DIR).join(FILE)
    }

    /// The record under `data_dir`; empty when there is none or it cannot be read.
    #[must_use]
    pub fn load(data_dir: &Path) -> Self {
        let Ok(file) = std::fs::File::open(Self::path(data_dir)) else {
            return Self::default();
        };
        let mut text = String::new();
        if file.take(MAX_FILE_BYTES).read_to_string(&mut text).is_err() {
            return Self::default();
        }
        serde_json::from_str(&text).unwrap_or_default()
    }

    /// Store the record under `data_dir`: a temp file (owner-only on Unix) in the same
    /// folder, then a rename.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Io`] when the folder or file cannot be written.
    pub fn save(&self, data_dir: &Path) -> crate::Result<()> {
        let path = Self::path(data_dir);
        let io = |source| crate::Error::Io {
            path: path.clone(),
            source,
        };
        let dir = path
            .parent()
            .ok_or_else(|| io(std::io::Error::other("no folder")))?;
        std::fs::create_dir_all(dir).map_err(io)?;
        let json = serde_json::to_vec(self).map_err(|e| io(std::io::Error::other(e)))?;
        let tmp = crate::fsutil::unique_temp_path(dir, FILE);
        crate::claude_limits::write_private(&tmp, &json).map_err(io)?;
        std::fs::rename(&tmp, &path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            io(e)
        })
    }

    /// The latest run.
    #[must_use]
    pub fn latest(&self) -> Option<&ScanRun> {
        self.runs.last()
    }

    /// The latest run the schedule started.
    #[must_use]
    pub fn latest_scheduled(&self) -> Option<&ScanRun> {
        self.runs.iter().rev().find(|r| r.scheduled)
    }

    /// Add `run`: fill in which groups are new, remember its fingerprints, forget
    /// those unseen for 90 days, keep the groups of the latest run only, and drop the
    /// oldest runs beyond [`MAX_RUNS`]. Returns the run as recorded.
    pub fn record(&mut self, mut run: ScanRun) -> &ScanRun {
        // The first run on record is the baseline: nothing in it is news.
        if !self.runs.is_empty() {
            let mut listed = BTreeSet::new();
            run.new = run
                .groups
                .iter()
                .filter(|g| !self.known.contains_key(&g.fingerprint))
                .filter(|g| listed.insert((g.fingerprint.clone(), g.kind)))
                .cloned()
                .collect();
        }
        for g in &run.groups {
            let seen = self.known.entry(g.fingerprint.clone()).or_insert(Seen {
                first_ms: run.at_ms,
                last_ms: run.at_ms,
            });
            seen.last_ms = seen.last_ms.max(run.at_ms);
        }
        let cutoff = run.at_ms.saturating_sub(FORGET_AFTER_MS);
        self.known.retain(|_, s| s.last_ms >= cutoff);
        for older in &mut self.runs {
            older.groups = Vec::new();
        }
        self.runs.push(run);
        let excess = self.runs.len().saturating_sub(MAX_RUNS);
        self.runs.drain(..excess);
        &self.runs[self.runs.len() - 1]
    }

    /// The time after which a first sighting counts as new in the Hygiene view: the run
    /// before the latest scheduled one (or before the latest run, without a schedule).
    /// When that run is the first on record, the first run itself: nothing in the
    /// baseline is new, anything found after it is. `None` before any run.
    #[must_use]
    pub fn baseline_ms(&self) -> Option<u64> {
        let anchor = self
            .runs
            .iter()
            .rposition(|r| r.scheduled)
            .or_else(|| self.runs.len().checked_sub(1))?;
        self.runs.get(anchor.saturating_sub(1)).map(|r| r.at_ms)
    }

    /// True when `fingerprint` was first seen after [`ScanLog::baseline_ms`].
    #[must_use]
    pub fn is_new(&self, fingerprint: &str) -> bool {
        self.baseline_ms().is_some_and(|b| {
            self.known
                .get(fingerprint)
                .is_some_and(|seen| seen.first_ms > b)
        })
    }

    /// True when a scan that is *not* recorded (the CLI's `--since-last`, the MCP
    /// server's `since_last`) should mark `fingerprint` as new: the record has runs, and
    /// either no run on it has seen this fingerprint (or not for 90 days), or the
    /// Hygiene view still marks it ([`ScanLog::is_new`]). False without a record:
    /// nothing is new before a baseline exists.
    #[must_use]
    pub fn is_new_to_record(&self, fingerprint: &str) -> bool {
        !self.runs.is_empty() && (!self.known.contains_key(fingerprint) || self.is_new(fingerprint))
    }

    /// Distinct fingerprints of the latest run that [`ScanLog::is_new`] marks.
    #[must_use]
    pub fn new_in_latest(&self) -> usize {
        self.latest().map_or(0, |run| {
            run.groups
                .iter()
                .map(|g| g.fingerprint.as_str())
                .filter(|f| self.is_new(f))
                .collect::<BTreeSet<_>>()
                .len()
        })
    }
}

/// Add `run` to the record under `data_dir` and store it. Returns the record as stored
/// (its latest run is `run`, with `new` filled in).
///
/// # Errors
///
/// Returns [`crate::Error::Io`] when the record cannot be written.
pub fn record(data_dir: &Path, run: ScanRun) -> crate::Result<ScanLog> {
    let _guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut log = ScanLog::load(data_dir);
    log.record(run);
    log.save(data_dir)?;
    Ok(log)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 60 * 60 * 1000;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("yardmaster-scans-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn group(fp: &str, confidence: Confidence) -> ScannedGroup {
        ScannedGroup {
            fingerprint: fp.to_owned(),
            kind: SecretKind::KnownToken,
            confidence,
            label: "GitHub token".to_owned(),
        }
    }

    fn run(at_ms: u64, scheduled: bool, groups: &[ScannedGroup]) -> ScanRun {
        ScanRun {
            at_ms,
            scheduled,
            groups: groups.to_vec(),
            ..ScanRun::default()
        }
    }

    #[test]
    fn the_first_run_is_a_silent_baseline() {
        let mut log = ScanLog::default();
        let a = group("aaaaaaaaaaaa", Confidence::High);
        let recorded = log.record(run(HOUR, true, &[a])).clone();
        assert!(recorded.new.is_empty(), "{:?}", recorded.new);
        assert_eq!(recorded.new_high(), 0);
        assert_eq!(log.new_in_latest(), 0);
        assert!(!log.is_new("aaaaaaaaaaaa"));
    }

    #[test]
    fn only_fingerprints_never_seen_are_new() {
        let mut log = ScanLog::default();
        let a = group("aaaaaaaaaaaa", Confidence::High);
        let b = group("bbbbbbbbbbbb", Confidence::High);
        let c = group("cccccccccccc", Confidence::Medium);
        log.record(run(HOUR, true, std::slice::from_ref(&a)));
        let second = log
            .record(run(2 * HOUR, true, &[a.clone(), b.clone(), c.clone()]))
            .clone();
        let new: Vec<&str> = second.new.iter().map(|g| g.fingerprint.as_str()).collect();
        assert_eq!(new, ["bbbbbbbbbbbb", "cccccccccccc"]);
        // Medium counts as new but does not notify.
        assert_eq!(second.new_high(), 1);
        assert_eq!(log.new_in_latest(), 2);
        assert!(log.is_new("bbbbbbbbbbbb") && !log.is_new("aaaaaaaaaaaa"));

        // Seen again: no longer new to the next scheduled run.
        let third = log.record(run(3 * HOUR, true, &[a, b, c])).clone();
        assert!(third.new.is_empty(), "{:?}", third.new);
        assert_eq!(log.new_in_latest(), 0);
    }

    #[test]
    fn a_click_after_a_scheduled_run_keeps_its_new_marks() {
        let mut log = ScanLog::default();
        let a = group("aaaaaaaaaaaa", Confidence::High);
        let b = group("bbbbbbbbbbbb", Confidence::High);
        log.record(run(HOUR, true, std::slice::from_ref(&a)));
        log.record(run(2 * HOUR, true, &[a.clone(), b.clone()]));
        // The user opens Hygiene and scans: b is still marked, being new since the
        // scan before the latest scheduled one.
        log.record(run(3 * HOUR, false, &[a, b]));
        assert_eq!(log.baseline_ms(), Some(HOUR));
        assert!(log.is_new("bbbbbbbbbbbb"));
        assert_eq!(log.new_in_latest(), 1);
    }

    #[test]
    fn without_a_schedule_new_means_since_the_previous_scan() {
        let mut log = ScanLog::default();
        let a = group("aaaaaaaaaaaa", Confidence::High);
        let b = group("bbbbbbbbbbbb", Confidence::High);
        log.record(run(HOUR, false, std::slice::from_ref(&a)));
        log.record(run(2 * HOUR, false, &[a.clone(), b.clone()]));
        assert!(log.is_new("bbbbbbbbbbbb"));
        log.record(run(3 * HOUR, false, &[a, b]));
        assert!(!log.is_new("bbbbbbbbbbbb"));
    }

    #[test]
    fn a_scheduled_baseline_still_marks_later_clicks() {
        // The schedule's first run is the baseline; a click later finds something.
        let mut log = ScanLog::default();
        let a = group("aaaaaaaaaaaa", Confidence::High);
        let b = group("bbbbbbbbbbbb", Confidence::High);
        log.record(run(HOUR, true, std::slice::from_ref(&a)));
        log.record(run(2 * HOUR, false, &[a, b]));
        assert!(log.is_new("bbbbbbbbbbbb"));
        assert!(!log.is_new("aaaaaaaaaaaa"));
    }

    #[test]
    fn an_unrecorded_scan_marks_unseen_and_still_new_fingerprints() {
        let mut log = ScanLog::default();
        assert!(!log.is_new_to_record("zzzzzzzzzzzz"), "no record, no news");
        let a = group("aaaaaaaaaaaa", Confidence::High);
        let b = group("bbbbbbbbbbbb", Confidence::High);
        log.record(run(HOUR, true, std::slice::from_ref(&a)));
        assert!(!log.is_new_to_record("aaaaaaaaaaaa"), "baseline");
        assert!(log.is_new_to_record("zzzzzzzzzzzz"), "never recorded");
        log.record(run(2 * HOUR, true, &[a, b]));
        // Recorded by the latest scheduled run, still new in the Hygiene view.
        assert!(log.is_new_to_record("bbbbbbbbbbbb"));
        assert!(!log.is_new_to_record("aaaaaaaaaaaa"));
    }

    #[test]
    fn runs_are_capped_and_only_the_latest_keeps_groups() {
        let mut log = ScanLog::default();
        let a = group("aaaaaaaaaaaa", Confidence::High);
        for i in 0..(MAX_RUNS as u64 + 5) {
            log.record(run(i * HOUR + 1, true, std::slice::from_ref(&a)));
        }
        assert_eq!(log.runs.len(), MAX_RUNS);
        assert_eq!(log.runs[0].at_ms, 5 * HOUR + 1);
        assert!(log.runs[..MAX_RUNS - 1].iter().all(|r| r.groups.is_empty()));
        assert_eq!(log.latest().map(|r| r.groups.len()), Some(1));
    }

    #[test]
    fn fingerprints_unseen_for_90_days_are_forgotten_and_new_again() {
        let mut log = ScanLog::default();
        let a = group("aaaaaaaaaaaa", Confidence::High);
        let b = group("bbbbbbbbbbbb", Confidence::High);
        log.record(run(HOUR, true, std::slice::from_ref(&a)));
        log.record(run(
            HOUR + FORGET_AFTER_MS + 1,
            true,
            std::slice::from_ref(&b),
        ));
        assert!(!log.known.contains_key("aaaaaaaaaaaa"));
        let back = log
            .record(run(HOUR + FORGET_AFTER_MS + 2, true, &[a]))
            .clone();
        assert_eq!(back.new.len(), 1);
    }

    #[test]
    fn the_record_round_trips_owner_only_and_never_holds_a_preview() {
        let dir = temp_dir("round-trip");
        let report = SecretReport {
            groups: vec![super::super::SecretGroup {
                kind: SecretKind::KnownToken,
                confidence: Confidence::High,
                label: "GitHub token".to_owned(),
                key: None,
                fingerprint: "0123456789ab".to_owned(),
                hits: vec![super::super::SecretHit {
                    location: super::super::Location {
                        file: PathBuf::from("/tmp/x.jsonl"),
                        line: 3,
                        session: None,
                        r#where: super::super::Where::Prompt,
                    },
                    preview: "token ghp_•••••••• here".to_owned(),
                }],
                sessions: 0,
                files: 1,
            }],
            files_scanned: 4,
            bytes: 1024,
            ..SecretReport::default()
        };
        let first = ScanRun::from_report(&report, HOUR, 1500, true);
        assert_eq!((first.high, first.medium, first.files_scanned), (1, 0, 4));
        let log = record(dir.as_path(), first).expect("record");
        assert_eq!(log.runs.len(), 1);
        assert_eq!(ScanLog::load(dir.as_path()), log);
        let text = std::fs::read_to_string(ScanLog::path(dir.as_path())).expect("read");
        assert!(!text.contains("ghp_"), "{text}");
        assert!(!text.contains("x.jsonl"), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(ScanLog::path(dir.as_path()))
                .expect("meta")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_broken_record_starts_afresh() {
        let dir = temp_dir("broken");
        let path = ScanLog::path(dir.as_path());
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&path, "{not json").expect("write");
        assert_eq!(ScanLog::load(dir.as_path()), ScanLog::default());
    }
}
