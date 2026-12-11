//! What Spotlight costs this Mac, before and after the feature was turned on.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use yardmaster_core::ImpactRange;

use super::Runner;

/// One reading of Spotlight's processes (`mds`, `mds_stores`, `mdworker`,
/// `mdworker_shared`, `corespotlightd`, `mdbulkimport`), summed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    /// When, in ms since the Unix epoch.
    pub at_ms: u64,
    /// CPU in percent of one core (`ps` `%cpu`, summed; may pass 100).
    pub cpu_pct: f64,
    /// Resident memory in KiB, summed.
    pub rss_kb: u64,
    /// CPU time the processes used so far, in seconds, summed.
    pub cpu_secs: f64,
}

/// Averages over a span.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// Hours with samples.
    pub hours: f64,
    /// Average CPU percent.
    pub cpu_avg: f64,
    /// Highest CPU percent seen.
    pub cpu_peak: f64,
    /// Average resident memory, MiB.
    pub rss_avg_mb: f64,
    /// Highest resident memory, MiB.
    pub rss_peak_mb: f64,
    /// CPU seconds Spotlight used per hour.
    pub cpu_secs_per_hour: f64,
}

/// The impact box.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Impact {
    /// The span summed over.
    pub range: ImpactRange,
    /// When the feature was last turned on; `None` while it is off or never was.
    pub enabled_at_ms: Option<u64>,
    /// Before it was turned on (within the range).
    pub before: Option<Window>,
    /// Since it was turned on (within the range).
    pub after: Option<Window>,
    /// File changes in excluded folders Spotlight did not have to read (within the
    /// range).
    pub skipped_changes: Option<u64>,
    /// The latest reading.
    pub now: Option<Sample>,
    /// CPU seconds Spotlight did not spend since it was turned on (within the range):
    /// the drop in CPU seconds an hour, before to after, times the hours after. An
    /// estimate; `None` without both windows, never below zero.
    #[serde(default)]
    pub cpu_saved_secs: Option<f64>,
}

/// One line of `impact.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Line {
    /// An hour's summary.
    Hour {
        /// Start of the hour, ms since the Unix epoch.
        at_ms: u64,
        /// Whether the feature was on for that hour.
        enabled: bool,
        /// Samples in it.
        samples: u32,
        /// Averages and peaks.
        window: Window,
        /// Changes in excluded folders during the hour.
        skipped_changes: u64,
    },
    /// The feature was turned on.
    Enabled {
        /// When.
        at_ms: u64,
    },
    /// The feature was turned off.
    Disabled {
        /// When.
        at_ms: u64,
    },
}

/// `<data_dir>/spotlight/impact.jsonl`.
#[must_use]
pub fn file(data_dir: &Path) -> PathBuf {
    super::dir(data_dir).join("impact.jsonl")
}

const PROCESSES: [&str; 6] = [
    "mds",
    "mds_stores",
    "mdworker",
    "mdworker_shared",
    "corespotlightd",
    "mdbulkimport",
];
const HOUR_MS: u64 = 3_600_000;
const DAY_MS: u64 = 24 * HOUR_MS;
const SAMPLE_SECS: f64 = 60.0;
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
const KEEP_LINES: usize = 10_000;
const MAX_CHURN_THREADS: usize = 4;

/// Reads Spotlight's processes once through `/bin/ps`; `None` when `ps` fails.
#[must_use]
pub fn sample(runner: &dyn Runner) -> Option<Sample> {
    let args: Vec<OsString> = vec!["-Ao".into(), "pid=,uid=,pcpu=,rss=,time=,comm=".into()];
    let out = runner
        .run(Path::new("/bin/ps"), &args, None, Duration::from_secs(5))
        .ok()?;
    out.ok().then(|| parse_ps(&out.stdout, super::now_ms()))
}

/// Sums the Spotlight processes in `ps -Ao pid=,uid=,pcpu=,rss=,time=,comm=` output.
#[must_use]
pub fn parse_ps(text: &str, at_ms: u64) -> Sample {
    let mut s = Sample {
        at_ms,
        ..Sample::default()
    };
    for line in text.lines() {
        let mut rest = line.trim();
        let mut f = [""; 5];
        for slot in &mut f {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            *slot = &rest[..end];
            rest = rest[end..].trim_start();
        }
        let name = rest.rsplit('/').next().unwrap_or("").trim();
        if !PROCESSES.contains(&name) {
            continue;
        }
        s.cpu_pct += f[2].parse::<f64>().unwrap_or(0.0);
        s.rss_kb += f[3].parse::<u64>().unwrap_or(0);
        s.cpu_secs += parse_cpu_time(f[4]);
    }
    s
}

/// `[[dd-]hh:]mm:ss[.ss]` in seconds; 0 when it does not parse.
fn parse_cpu_time(t: &str) -> f64 {
    let (days, clock) = match t.split_once('-') {
        Some((d, c)) => (d.parse::<f64>().unwrap_or(0.0), c),
        None => (0.0, t),
    };
    let mut secs = days * 86_400.0;
    let mut unit = 1.0;
    for part in clock.rsplit(':') {
        let Ok(v) = part.parse::<f64>() else {
            return 0.0;
        };
        secs += v * unit;
        unit *= 60.0;
    }
    secs
}

/// Every readable line of the log (unreadable lines skipped).
#[must_use]
pub fn load(file: &Path) -> Vec<Line> {
    let Ok(text) = fs::read_to_string(file) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| serde_json::from_str::<Line>(l).ok())
        .collect()
}

fn append(file: &Path, line: &Line) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        super::record::create_private_dir(dir)?;
    }
    let mut text = serde_json::to_string(line).map_err(io::Error::other)?;
    text.push('\n');
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(file)?.write_all(text.as_bytes())?;
    bound(file)
}

/// Rewrites the log with its newest lines once it passes the size limit.
fn bound(file: &Path) -> io::Result<()> {
    if fs::metadata(file)?.len() <= MAX_LOG_BYTES {
        return Ok(());
    }
    let text = fs::read_to_string(file)?;
    let lines: Vec<&str> = text.lines().collect();
    let keep = &lines[lines.len().saturating_sub(KEEP_LINES)..];
    let mut out = keep.join("\n");
    out.push('\n');
    super::record::write_private(file, out.as_bytes())
}

/// Appends an `Enabled` or `Disabled` line.
///
/// # Errors
///
/// When the log cannot be written.
pub fn mark(file: &Path, enabled: bool, at_ms: u64) -> io::Result<()> {
    let line = if enabled {
        Line::Enabled { at_ms }
    } else {
        Line::Disabled { at_ms }
    };
    append(file, &line)
}

#[derive(Debug)]
struct Bucket {
    hour: u64,
    enabled: bool,
    samples: Vec<Sample>,
    skipped: u64,
}

impl Bucket {
    #[allow(clippy::cast_precision_loss)] // sample counts and KiB are small
    fn line(&self) -> Option<Line> {
        let first = self.samples.first()?;
        let last = self.samples.last()?;
        let n = self.samples.len() as f64;
        let cpu_avg = self.samples.iter().map(|s| s.cpu_pct).sum::<f64>() / n;
        let cpu_peak = self.samples.iter().map(|s| s.cpu_pct).fold(0.0, f64::max);
        let rss_sum: u64 = self.samples.iter().map(|s| s.rss_kb).sum();
        let rss_peak = self.samples.iter().map(|s| s.rss_kb).max().unwrap_or(0);
        let delta = last.cpu_secs - first.cpu_secs;
        let span = last.at_ms.saturating_sub(first.at_ms) as f64 / 1000.0;
        let per_hour = if self.samples.len() > 1 && delta >= 0.0 && span > 0.0 {
            delta / span * 3600.0
        } else {
            cpu_avg / 100.0 * 3600.0
        };
        Some(Line::Hour {
            at_ms: self.hour,
            enabled: self.enabled,
            samples: u32::try_from(self.samples.len()).unwrap_or(u32::MAX),
            window: Window {
                hours: (n * SAMPLE_SECS / 3600.0).min(1.0),
                cpu_avg,
                cpu_peak,
                rss_avg_mb: rss_sum as f64 / n / 1024.0,
                rss_peak_mb: rss_peak as f64 / 1024.0,
                cpu_secs_per_hour: per_hour,
            },
            skipped_changes: self.skipped,
        })
    }
}

/// Collects samples and writes one `Hour` line per hour.
#[derive(Debug, Default)]
pub struct Recorder {
    file: PathBuf,
    open: Option<Bucket>,
}

impl Recorder {
    /// A recorder writing to `file`.
    #[must_use]
    pub fn new(file: PathBuf) -> Self {
        Self { file, open: None }
    }

    /// Adds a sample; writes the finished hour's line when `s` starts a new hour.
    ///
    /// # Errors
    ///
    /// When the log cannot be written.
    pub fn push(&mut self, s: Sample, enabled: bool, skipped_changes: u64) -> io::Result<()> {
        let hour = s.at_ms - s.at_ms % HOUR_MS;
        let same = self
            .open
            .as_ref()
            .is_some_and(|b| b.hour == hour && b.enabled == enabled);
        if !same {
            if let Some(line) = self.open.as_ref().and_then(Bucket::line) {
                append(&self.file, &line)?;
            }
            self.open = Some(Bucket {
                hour,
                enabled,
                samples: Vec::new(),
                skipped: 0,
            });
        }
        if let Some(b) = self.open.as_mut() {
            b.samples.push(s);
            b.skipped = skipped_changes;
        }
        Ok(())
    }
}

/// Hours combined: hours summed, averages weighted by hours, peaks maxed.
fn combine<'a>(windows: impl Iterator<Item = &'a Window>) -> Window {
    let mut total = Window::default();
    let mut weighted = Window::default();
    for w in windows {
        total.hours += w.hours;
        total.cpu_peak = total.cpu_peak.max(w.cpu_peak);
        total.rss_peak_mb = total.rss_peak_mb.max(w.rss_peak_mb);
        weighted.cpu_avg += w.cpu_avg * w.hours;
        weighted.rss_avg_mb += w.rss_avg_mb * w.hours;
        weighted.cpu_secs_per_hour += w.cpu_secs_per_hour * w.hours;
    }
    if total.hours > 0.0 {
        total.cpu_avg = weighted.cpu_avg / total.hours;
        total.rss_avg_mb = weighted.rss_avg_mb / total.hours;
        total.cpu_secs_per_hour = weighted.cpu_secs_per_hour / total.hours;
    }
    total
}

/// The impact box for `range`, from the log and the latest reading.
#[must_use]
pub fn summarize(lines: &[Line], range: ImpactRange, now_ms: u64, now: Option<Sample>) -> Impact {
    let mut enabled_at_ms = None;
    for l in lines {
        match l {
            Line::Enabled { at_ms } => enabled_at_ms = Some(*at_ms),
            Line::Disabled { .. } => enabled_at_ms = None,
            Line::Hour { .. } => {}
        }
    }
    let cutoff = match range {
        ImpactRange::Week => now_ms.saturating_sub(7 * DAY_MS),
        ImpactRange::Month => now_ms.saturating_sub(30 * DAY_MS),
        ImpactRange::Total => 0,
    };
    let (before_from, before_to) = match enabled_at_ms {
        Some(t) => (t.saturating_sub(30 * DAY_MS), t),
        None => (cutoff, u64::MAX),
    };
    let mut after = Vec::new();
    let mut before = Vec::new();
    let mut skipped = 0u64;
    for l in lines {
        if let Line::Hour {
            at_ms,
            enabled,
            window,
            skipped_changes,
            ..
        } = l
        {
            if *enabled && *at_ms >= cutoff {
                after.push(window);
                skipped = skipped.saturating_add(*skipped_changes);
            } else if !*enabled && *at_ms >= before_from && *at_ms < before_to {
                before.push(window);
            }
        }
    }
    let before = (!before.is_empty()).then(|| combine(before.into_iter()));
    let after = (!after.is_empty()).then(|| combine(after.into_iter()));
    let cpu_saved_secs = before
        .zip(after)
        .map(|(b, a)| ((b.cpu_secs_per_hour - a.cpu_secs_per_hour) * a.hours).max(0.0));
    Impact {
        range,
        enabled_at_ms,
        before,
        skipped_changes: after.is_some().then_some(skipped),
        after,
        now,
        cpu_saved_secs,
    }
}

/// Files in `folder` modified since `since` (walks at most `max_entries` entries, does
/// not follow links); `None` when the folder cannot be read or the walk was cut short.
#[must_use]
pub fn changes_since(folder: &Path, since: SystemTime, max_entries: usize) -> Option<u64> {
    let root = fs::read_dir(folder).ok()?;
    let mut stack = vec![root];
    let mut seen = 0usize;
    let mut changed = 0u64;
    while let Some(dir) = stack.pop() {
        for entry in dir.flatten() {
            seen += 1;
            if seen > max_entries {
                return None;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if let Ok(rd) = fs::read_dir(entry.path()) {
                    stack.push(rd);
                }
            } else if kind.is_file()
                && entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|t| t >= since)
            {
                changed += 1;
            }
        }
    }
    Some(changed)
}

/// Files changed over the last 24 hours in each measured folder (`churn.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Churn {
    /// When it was measured, ms since the Unix epoch.
    pub at_ms: u64,
    /// Folder path → files changed in the 24 hours before `at_ms`.
    pub folders: std::collections::BTreeMap<String, u64>,
}

/// `<data_dir>/spotlight/churn.json`.
#[must_use]
pub fn churn_file(data_dir: &Path) -> PathBuf {
    super::dir(data_dir).join("churn.json")
}

/// The stored change counts; empty when missing or unreadable.
#[must_use]
pub fn load_churn(data_dir: &Path) -> Churn {
    fs::read(churn_file(data_dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Stores change counts (atomic, 0600).
///
/// # Errors
///
/// When the file cannot be written.
pub fn save_churn(data_dir: &Path, churn: &Churn) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(churn).map_err(io::Error::other)?;
    super::record::write_private(&churn_file(data_dir), &bytes)
}

/// Measures [`changes_since`] (24 hours, [`CHURN_MAX_ENTRIES`] each) for `folders`.
#[must_use]
pub fn measure_churn(folders: &[PathBuf], now_ms: u64) -> Churn {
    let since = UNIX_EPOCH + Duration::from_millis(now_ms.saturating_sub(DAY_MS));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let found = std::sync::Mutex::new(std::collections::BTreeMap::new());
    std::thread::scope(|scope| {
        for _ in 0..MAX_CHURN_THREADS.min(folders.len()) {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(folder) = folders.get(i) else {
                    break;
                };
                if let Some(n) = changes_since(folder, since, CHURN_MAX_ENTRIES) {
                    if let Ok(mut map) = found.lock() {
                        map.insert(folder.to_string_lossy().into_owned(), n);
                    }
                }
            });
        }
    });
    Churn {
        at_ms: now_ms,
        folders: found.into_inner().unwrap_or_default(),
    }
}

/// The most entries one folder's change walk reads.
pub const CHURN_MAX_ENTRIES: usize = 200_000;

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::super::run::fake::{ok, Fake};
    use super::*;

    const PS: &str = "    1     0   0.0   1000   0:01.00 /sbin/launchd\n\
  100   501  12.5  20480  1:02.50 /System/Library/Frameworks/CoreServices.framework/Frameworks/Metadata.framework/Versions/A/Support/mds\n\
  101     0   3.0   4096 01:00:00 /usr/libexec/mds_stores\n\
  102   501   1.5   2048 1-00:00:10.5 mdworker_shared\n\
  103   501   9.0   9999   0:10.00 /Applications/My mds app/Contents/MacOS/other\n\
  104   501   2.0   1024   0:00.50 /Applications/Some Dir/mdworker\n\
  105   501   0.0      0   0:00.00 /usr/bin/mdsx\n";

    #[test]
    fn parses_ps_sums() {
        let s = parse_ps(PS, 7);
        assert_eq!(s.at_ms, 7);
        assert!((s.cpu_pct - 19.0).abs() < 1e-9);
        assert_eq!(s.rss_kb, 20480 + 4096 + 2048 + 1024);
        let want = 62.5 + 3600.0 + 86_410.5 + 0.5;
        assert!((s.cpu_secs - want).abs() < 1e-6);
    }

    #[test]
    fn parse_ps_no_match_is_zero() {
        let s = parse_ps("1 0 5.0 100 0:01.00 /sbin/launchd\n\ngarbage\n", 3);
        assert_eq!(
            s,
            Sample {
                at_ms: 3,
                ..Sample::default()
            }
        );
    }

    #[test]
    fn sample_runs_ps() {
        let fake = Fake::new(|_| ok(PS));
        let s = sample(&fake).unwrap();
        assert!((s.cpu_pct - 19.0).abs() < 1e-9);
        let calls = fake.calls();
        assert_eq!(calls[0].program, Path::new("/bin/ps"));
        assert_eq!(calls[0].args, ["-Ao", "pid=,uid=,pcpu=,rss=,time=,comm="]);
        let bad = Fake::new(|_| {
            Ok(super::super::run::Output {
                code: Some(1),
                ..Default::default()
            })
        });
        assert!(sample(&bad).is_none());
        let err = Fake::new(|_| Err(io::Error::other("no")));
        assert!(sample(&err).is_none());
    }

    fn smp(at_ms: u64, cpu: f64, rss: u64, secs: f64) -> Sample {
        Sample {
            at_ms,
            cpu_pct: cpu,
            rss_kb: rss,
            cpu_secs: secs,
        }
    }

    #[test]
    fn recorder_rolls_hours_and_switches() {
        let dir = tempfile::tempdir().unwrap();
        let f = file(dir.path());
        let mut r = Recorder::new(f.clone());
        let h = 10 * HOUR_MS;
        r.push(smp(h + 1000, 10.0, 2048, 100.0), false, 1).unwrap();
        r.push(smp(h + 61_000, 30.0, 4096, 112.0), false, 2)
            .unwrap();
        assert!(load(&f).is_empty());
        r.push(smp(h + HOUR_MS + 5, 5.0, 1024, 120.0), false, 0)
            .unwrap();
        r.push(smp(h + HOUR_MS + 60_005, 5.0, 1024, 121.0), true, 4)
            .unwrap();
        let lines = load(&f);
        assert_eq!(lines.len(), 2);
        let Line::Hour {
            at_ms,
            enabled,
            samples,
            window,
            skipped_changes,
        } = &lines[0]
        else {
            panic!("not an hour");
        };
        assert_eq!(
            (*at_ms, *enabled, *samples, *skipped_changes),
            (h, false, 2, 2)
        );
        assert!((window.hours - 120.0 / 3600.0).abs() < 1e-9);
        assert!((window.cpu_avg - 20.0).abs() < 1e-9);
        assert!((window.cpu_peak - 30.0).abs() < 1e-9);
        assert!((window.rss_avg_mb - 3.0).abs() < 1e-9);
        assert!((window.rss_peak_mb - 4.0).abs() < 1e-9);
        assert!((window.cpu_secs_per_hour - 12.0 / 60.0 * 3600.0).abs() < 1e-6);
        let Line::Hour {
            at_ms,
            enabled,
            samples,
            window,
            ..
        } = &lines[1]
        else {
            panic!("not an hour");
        };
        assert_eq!((*at_ms, *enabled, *samples), (h + HOUR_MS, false, 1));
        // one sample: falls back to cpu_avg
        assert!((window.cpu_secs_per_hour - 180.0).abs() < 1e-9);
    }

    #[test]
    fn negative_delta_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let f = file(dir.path());
        let mut r = Recorder::new(f.clone());
        r.push(smp(0, 10.0, 1024, 500.0), true, 0).unwrap();
        r.push(smp(60_000, 10.0, 1024, 5.0), true, 0).unwrap();
        r.push(smp(HOUR_MS, 0.0, 0, 0.0), true, 0).unwrap();
        let Line::Hour { window, .. } = &load(&f)[0] else {
            panic!("not an hour");
        };
        assert!((window.cpu_secs_per_hour - 360.0).abs() < 1e-9);
    }

    #[test]
    fn log_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let f = file(dir.path());
        let line = Line::Disabled { at_ms: 1 };
        let one = serde_json::to_string(&line).unwrap();
        let mut big = String::new();
        let count = usize::try_from(MAX_LOG_BYTES).unwrap() / (one.len() + 1) + 100;
        for i in 0..count {
            big.push_str(&serde_json::to_string(&Line::Enabled { at_ms: i as u64 }).unwrap());
            big.push('\n');
        }
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(&f, big).unwrap();
        mark(&f, false, 99_999_999).unwrap();
        let lines = load(&f);
        assert_eq!(lines.len(), KEEP_LINES);
        assert_eq!(lines.last(), Some(&Line::Disabled { at_ms: 99_999_999 }));
    }

    fn hour(at: u64, enabled: bool, cpu: f64, hours: f64, skipped: u64) -> Line {
        Line::Hour {
            at_ms: at,
            enabled,
            samples: 1,
            window: Window {
                hours,
                cpu_avg: cpu,
                cpu_peak: cpu * 2.0,
                rss_avg_mb: cpu,
                rss_peak_mb: cpu * 3.0,
                cpu_secs_per_hour: cpu * 10.0,
            },
            skipped_changes: skipped,
        }
    }

    #[test]
    fn summarize_before_after_and_ranges() {
        let now = 100 * DAY_MS;
        let on = now - 10 * DAY_MS;
        let lines = vec![
            hour(on - 40 * DAY_MS, false, 99.0, 1.0, 0),
            hour(on - 2 * DAY_MS, false, 20.0, 1.0, 0),
            hour(on - DAY_MS, false, 40.0, 3.0, 0),
            Line::Enabled { at_ms: on },
            hour(on + DAY_MS, true, 10.0, 1.0, 5),
            hour(now - HOUR_MS, true, 30.0, 3.0, 7),
        ];
        let i = summarize(&lines, ImpactRange::Total, now, None);
        assert_eq!(i.enabled_at_ms, Some(on));
        let b = i.before.unwrap();
        assert!((b.hours - 4.0).abs() < 1e-9);
        assert!((b.cpu_avg - 35.0).abs() < 1e-9);
        assert!((b.cpu_peak - 80.0).abs() < 1e-9);
        let a = i.after.unwrap();
        assert!((a.hours - 4.0).abs() < 1e-9);
        assert!((a.cpu_avg - 25.0).abs() < 1e-9);
        assert!((a.cpu_secs_per_hour - 250.0).abs() < 1e-9);
        assert_eq!(i.skipped_changes, Some(12));
        let saved = (b.cpu_secs_per_hour - a.cpu_secs_per_hour) * a.hours;
        assert!(saved > 0.0);
        assert!((i.cpu_saved_secs.unwrap() - saved).abs() < 1e-9);
        let w = summarize(&lines, ImpactRange::Week, now, None);
        assert!((w.after.unwrap().hours - 3.0).abs() < 1e-9);
        assert_eq!(w.skipped_changes, Some(7));
    }

    #[test]
    fn summarize_disabled_and_empty() {
        let now = 100 * DAY_MS;
        let lines = vec![
            Line::Enabled { at_ms: 1 },
            Line::Disabled { at_ms: 2 },
            hour(now - 20 * DAY_MS, false, 10.0, 1.0, 0),
            hour(now - HOUR_MS, false, 30.0, 1.0, 0),
        ];
        let m = summarize(&lines, ImpactRange::Month, now, None);
        assert_eq!(m.enabled_at_ms, None);
        assert!((m.before.unwrap().cpu_avg - 20.0).abs() < 1e-9);
        assert!(m.after.is_none() && m.skipped_changes.is_none() && m.cpu_saved_secs.is_none());
        let w = summarize(&lines, ImpactRange::Week, now, None);
        assert!((w.before.unwrap().cpu_avg - 30.0).abs() < 1e-9);
        let e = summarize(&[], ImpactRange::Total, now, Some(Sample::default()));
        assert!(e.before.is_none() && e.after.is_none());
        assert_eq!(e.now, Some(Sample::default()));
    }

    #[test]
    fn mark_and_load_skip_bad_lines() {
        let dir = tempfile::tempdir().unwrap();
        let f = file(dir.path());
        assert!(load(&f).is_empty());
        mark(&f, true, 5).unwrap();
        let mut text = fs::read_to_string(&f).unwrap();
        text.push_str("not json\n");
        fs::write(&f, text).unwrap();
        mark(&f, false, 9).unwrap();
        assert_eq!(
            load(&f),
            vec![Line::Enabled { at_ms: 5 }, Line::Disabled { at_ms: 9 }]
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&f).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    fn touch(p: &Path, at: SystemTime) {
        fs::write(p, b"x").unwrap();
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }

    #[test]
    fn counts_recent_files() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let old = now - Duration::from_secs(3 * 86_400);
        let since = now - Duration::from_secs(86_400);
        fs::create_dir_all(dir.path().join("a/b")).unwrap();
        touch(&dir.path().join("new.txt"), now);
        touch(&dir.path().join("old.txt"), old);
        touch(&dir.path().join("a/b/new.txt"), now);
        touch(&dir.path().join("a/old.txt"), old);
        assert_eq!(changes_since(dir.path(), since, 100), Some(2));
        assert_eq!(changes_since(dir.path(), since, 3), None);
        assert_eq!(changes_since(&dir.path().join("missing"), since, 100), None);
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_links() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        touch(&outside.path().join("f.txt"), now);
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("f.txt"), dir.path().join("l.txt")).unwrap();
        let since = now - Duration::from_secs(60);
        assert_eq!(changes_since(dir.path(), since, 100), Some(0));
    }

    #[test]
    fn churn_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_churn(dir.path()), Churn::default());
        let mut c = Churn {
            at_ms: 42,
            ..Churn::default()
        };
        c.folders.insert("/x".into(), 3);
        save_churn(dir.path(), &c).unwrap();
        assert_eq!(load_churn(dir.path()), c);
        fs::write(churn_file(dir.path()), "junk").unwrap();
        assert_eq!(load_churn(dir.path()), Churn::default());
    }

    #[test]
    fn measures_churn_for_folders() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        touch(&a.path().join("n"), now);
        touch(&b.path().join("o"), now - Duration::from_secs(3 * 86_400));
        let now_ms = super::super::now_ms();
        let missing = a.path().join("missing");
        let c = measure_churn(
            &[a.path().to_path_buf(), b.path().to_path_buf(), missing],
            now_ms,
        );
        assert_eq!(c.at_ms, now_ms);
        assert_eq!(c.folders.len(), 2);
        assert_eq!(c.folders[&a.path().to_string_lossy().into_owned()], 1);
        assert_eq!(c.folders[&b.path().to_string_lossy().into_owned()], 0);
    }
}
