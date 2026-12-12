//! What Spotlight costs this Mac, before and after the feature was turned on.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use yardmaster_core::ImpactRange;

use super::powerlog::CpuHour;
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
    /// Hours with memory readings, which the memory figures average over. The CPU
    /// figures may come from powerlog and cover more (or other) hours than `hours`
    /// does for samples; `0` when there is no memory reading.
    #[serde(default)]
    pub mem_hours: f64,
}

/// One hour of the chart: the hour's averages and whether a folder was kept out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    /// Start of the hour, ms since the Unix epoch.
    pub at_ms: u64,
    /// Hours with samples (at most 1).
    pub hours: f64,
    /// Average CPU, percent of one core.
    pub cpu_avg: f64,
    /// Highest CPU, percent of one core.
    pub cpu_peak: f64,
    /// Average resident memory, MiB.
    pub rss_avg_mb: f64,
    /// Highest resident memory, MiB.
    pub rss_peak_mb: f64,
    /// Whether Yardmaster kept at least one folder out of Spotlight during the hour.
    pub kept: bool,
    /// Whether the hour has memory readings (the memory fields are 0 otherwise).
    #[serde(default)]
    pub memory: bool,
    /// Whether the hour overlaps Spotlight's settling time after a change of the list;
    /// such hours are drawn but count in neither window.
    #[serde(default)]
    pub settling: bool,
    /// CPU seconds saved so far, through this hour: the running total behind
    /// [`Impact::cpu_saved_secs`] (never below zero), on the hours "after" counts;
    /// `None` on every other hour.
    #[serde(default)]
    pub saved_secs: Option<f64>,
}

/// Where the CPU figures come from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuSource {
    /// Yardmaster's own samples of Spotlight's processes (`ps`, once a minute).
    #[default]
    Samples,
    /// The energy log macOS keeps (powerlog), with samples where it has a gap.
    Powerlog,
}

/// Files changed during one hour (see [`changes_by_hour`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeHour {
    /// Start of the hour, ms since the Unix epoch.
    pub at_ms: u64,
    /// Files changed in every measured folder.
    pub all: u64,
    /// Files changed in the folders Yardmaster keeps out of Spotlight.
    pub kept: u64,
}

/// The least hours each window needs before they are compared.
pub const MIN_COMPARE_HOURS: f64 = 6.0;
/// The least hours of memory readings "after" needs before memory is compared ("before"
/// needs one reading: Spotlight's memory changes slowly).
pub const MIN_MEMORY_HOURS: f64 = 1.0;
/// How long Spotlight takes to settle after Yardmaster changes its list (it removes the
/// folders kept out, or reads again the ones put back): hours overlapping that span
/// count in neither window.
pub const SETTLE_MS: u64 = 2 * HOUR_MS;
/// A powerlog hour needs at least this much coverage to stand in for samples.
const MIN_LOG_SECS: f64 = 60.0;

/// Logical CPU cores of this machine (1 when unknown).
#[must_use]
pub fn logical_cores() -> u32 {
    std::thread::available_parallelism()
        .ok()
        .and_then(|n| u32::try_from(n.get()).ok())
        .unwrap_or(1)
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
    /// range); `None` while nothing is kept out. Settling hours count: the changes were
    /// skipped all the same.
    pub skipped_changes: Option<u64>,
    /// The latest reading.
    pub now: Option<Sample>,
    /// CPU seconds Spotlight did not spend since it was turned on (within the range):
    /// the drop in CPU seconds an hour, before to after, times the hours after. An
    /// estimate, early while not [`Impact::comparable`]; `None` without both windows,
    /// never below zero.
    #[serde(default)]
    pub cpu_saved_secs: Option<f64>,
    /// The first hour Yardmaster kept a folder out of Spotlight, since the feature was
    /// last turned on; `None` while nothing is kept out.
    #[serde(default)]
    pub kept_since_ms: Option<u64>,
    /// Logical cores of this Mac, so CPU percent of one core can be shown as a share
    /// of the whole machine.
    #[serde(default)]
    pub cores: u32,
    /// Whether both windows have at least `min_hours` of samples.
    #[serde(default)]
    pub comparable: bool,
    /// Hours each window needs before they are compared ([`MIN_COMPARE_HOURS`]).
    #[serde(default)]
    pub min_hours: f64,
    /// One point per hour for the chart, oldest first.
    #[serde(default)]
    pub series: Vec<Point>,
    /// Files changed per hour over the last 24 hours, in all measured folders and in
    /// the kept-out ones, oldest first. [`summarize`] leaves it empty; the caller fills
    /// it with [`changes_by_hour`].
    #[serde(default)]
    pub changes_by_hour: Vec<ChangeHour>,
    /// Where the CPU figures come from.
    #[serde(default)]
    pub cpu_source: CpuSource,
    /// The first hour powerlog contributed, when it did.
    #[serde(default)]
    pub history_from_ms: Option<u64>,
    /// Whether "before" has a memory reading and "after" at least [`MIN_MEMORY_HOURS`].
    #[serde(default)]
    pub memory_comparable: bool,
    /// Until when Spotlight is settling after the latest change of the list, when that
    /// is still ahead.
    #[serde(default)]
    pub settle_until_ms: Option<u64>,
}

/// One line of `impact.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Line {
    /// An hour's summary.
    Hour {
        /// Start of the hour, ms since the Unix epoch.
        at_ms: u64,
        /// Whether Yardmaster kept at least one folder out of Spotlight during that
        /// hour (the field keeps its old name so older logs still read).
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
    /// An apply changed the list.
    Applied {
        /// When.
        at_ms: u64,
        /// Whether Yardmaster keeps at least one folder out afterwards.
        kept: bool,
        /// Folders put back into Spotlight (which reads them again); absent in older
        /// logs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        included: Option<u32>,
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
/// Two samples further apart than this have a gap between them (sleep, a hold).
const MAX_PAIR_SECS: f64 = 2.5 * SAMPLE_SECS;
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

/// Appends an `Applied` line: an apply changed the list, `kept` says whether
/// Yardmaster keeps at least one folder out afterwards, and `included` how many folders
/// it put back.
///
/// # Errors
///
/// When the log cannot be written.
pub fn mark_applied(file: &Path, at_ms: u64, kept: bool, included: u32) -> io::Result<()> {
    append(
        file,
        &Line::Applied {
            at_ms,
            kept,
            included: Some(included),
        },
    )
}

/// Whether an apply leaves Spotlight settling, so the next [`SETTLE_MS`] count in
/// neither window: it started or stopped keeping folders out (Spotlight purges or
/// reads again a whole set), or put folders back (Spotlight reads them again). Keeping
/// one more folder out while others already are only drops that folder's entries,
/// which is light, and does not settle. `included` is `None` for older logs, where only
/// the start or stop counts.
#[must_use]
pub fn apply_settles(was_kept: bool, kept: bool, included: Option<u32>) -> bool {
    was_kept != kept || included.is_some_and(|n| n > 0)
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
        self.samples.first()?;
        let n = self.samples.len() as f64;
        let cpu_avg = self.samples.iter().map(|s| s.cpu_pct).sum::<f64>() / n;
        let cpu_peak = self.samples.iter().map(|s| s.cpu_pct).fold(0.0, f64::max);
        let rss_sum: u64 = self.samples.iter().map(|s| s.rss_kb).sum();
        let rss_peak = self.samples.iter().map(|s| s.rss_kb).max().unwrap_or(0);
        // CPU time between consecutive samples, over the time between them; pairs with
        // a gap (the Mac slept, or samples were held) are left out, so sleep does not
        // dilute the rate.
        let (mut delta, mut span) = (0.0, 0.0);
        let mut broken = false;
        for pair in self.samples.windows(2) {
            let gap = pair[1].at_ms.saturating_sub(pair[0].at_ms) as f64 / 1000.0;
            let d = pair[1].cpu_secs - pair[0].cpu_secs;
            if d < 0.0 {
                broken = true;
            } else if gap > 0.0 && gap <= MAX_PAIR_SECS {
                delta += d;
                span += gap;
            }
        }
        let per_hour = if !broken && span > 0.0 {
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
                mem_hours: (n * SAMPLE_SECS / 3600.0).min(1.0),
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

    /// The open hour's line as it would be written now, so the current hour counts
    /// before it ends; `None` without samples.
    #[must_use]
    pub fn open_line(&self) -> Option<Line> {
        self.open.as_ref().and_then(Bucket::line)
    }

    /// Writes the open hour's line now (the app quitting); later samples in the same
    /// hour start a new line, which [`summarize`] merges with this one.
    ///
    /// # Errors
    ///
    /// When the log cannot be written.
    pub fn flush(&mut self) -> io::Result<()> {
        if let Some(line) = self.open.take().as_ref().and_then(Bucket::line) {
            append(&self.file, &line)?;
        }
        Ok(())
    }

    /// Writes the open hour's line at once when it was recorded with another
    /// `enabled` than now, so the readings before a change reach the log even when no
    /// sample follows (a hold after an apply, the app quitting).
    ///
    /// # Errors
    ///
    /// When the log cannot be written.
    pub fn close_if_changed(&mut self, enabled: bool) -> io::Result<()> {
        if self.open.as_ref().is_some_and(|b| b.enabled != enabled) {
            if let Some(line) = self.open.take().as_ref().and_then(Bucket::line) {
                append(&self.file, &line)?;
            }
        }
        Ok(())
    }
}

/// Hours combined: hours summed, CPU averages weighted by `hours`, memory averages by
/// `mem_hours`, peaks maxed.
fn combine<'a>(windows: impl Iterator<Item = &'a Window>) -> Window {
    let mut total = Window::default();
    let mut weighted = Window::default();
    for w in windows {
        total.hours += w.hours;
        total.mem_hours += w.mem_hours;
        total.cpu_peak = total.cpu_peak.max(w.cpu_peak);
        total.rss_peak_mb = total.rss_peak_mb.max(w.rss_peak_mb);
        weighted.cpu_avg += w.cpu_avg * w.hours;
        weighted.cpu_secs_per_hour += w.cpu_secs_per_hour * w.hours;
        weighted.rss_avg_mb += w.rss_avg_mb * w.mem_hours;
    }
    if total.hours > 0.0 {
        total.cpu_avg = weighted.cpu_avg / total.hours;
        total.cpu_secs_per_hour = weighted.cpu_secs_per_hour / total.hours;
    }
    if total.mem_hours > 0.0 {
        total.rss_avg_mb = weighted.rss_avg_mb / total.mem_hours;
    }
    total
}

/// One clock hour, from the samples and powerlog that fall in it.
#[derive(Debug, Default)]
struct Row {
    /// Sample windows (more than one when the hour was split by a change).
    sampled: Vec<Window>,
    /// Whether any sampled part had a folder kept out.
    sampled_kept: bool,
    skipped: u64,
    log: Option<CpuHour>,
}

impl Row {
    /// CPU from powerlog when it covers the hour, else from samples; memory from samples.
    fn window(&self) -> Window {
        let s = combine(self.sampled.iter());
        match self.log {
            Some(h) => Window {
                hours: h.covered_secs / 3600.0,
                cpu_avg: h.cpu_pct(),
                cpu_peak: h.peak_pct,
                cpu_secs_per_hour: h.cpu_secs / h.covered_secs * 3600.0,
                ..s
            },
            None => s,
        }
    }
}

/// Local hour of day (0–23) of `at`, from local midnight `day_start_ms`.
fn hour_of_day(at: u64, day_start_ms: u64) -> usize {
    let into = (at % DAY_MS + DAY_MS - day_start_ms % DAY_MS) % DAY_MS;
    usize::try_from(into / HOUR_MS).unwrap_or(0).min(23)
}

/// "Before" as a fair match for "after": Spotlight works when the Mac is used, so an
/// hour's CPU is set against before hours at the same local hour of day (the whole
/// before average where that hour has none), weighted as the after hours are. Hours,
/// peaks, and memory stay those of every before hour. Without after hours, the plain
/// average.
fn matched_before(
    before: &[(u64, Window)],
    after: &[(u64, Window)],
    day_start_ms: u64,
) -> Option<Window> {
    let (all, slots) = before_slots(before, day_start_ms)?;
    if after.is_empty() {
        return Some(all);
    }
    let (mut weight, mut avg, mut per_hour) = (0.0, 0.0, 0.0);
    for (at, a) in after {
        let b = slots[hour_of_day(*at, day_start_ms)].unwrap_or(all);
        weight += a.hours;
        avg += b.cpu_avg * a.hours;
        per_hour += b.cpu_secs_per_hour * a.hours;
    }
    if weight <= 0.0 {
        return Some(all);
    }
    Some(Window {
        cpu_avg: avg / weight,
        cpu_secs_per_hour: per_hour / weight,
        ..all
    })
}

/// Every before hour combined, and combined per local hour of day (`None` where that
/// hour has none); `None` without before hours.
fn before_slots(
    before: &[(u64, Window)],
    day_start_ms: u64,
) -> Option<(Window, Vec<Option<Window>>)> {
    if before.is_empty() {
        return None;
    }
    let all = combine(before.iter().map(|(_, w)| w));
    let mut by_hour: [Vec<Window>; 24] = Default::default();
    for (at, w) in before {
        by_hour[hour_of_day(*at, day_start_ms)].push(*w);
    }
    let slots = by_hour
        .iter()
        .map(|ws| {
            let c = combine(ws.iter());
            (c.hours > 0.0).then_some(c)
        })
        .collect();
    Some((all, slots))
}

/// CPU seconds saved through each after hour, oldest first: each hour's drop from the
/// before hours at the same hour of day ([`matched_before`]'s match), summed; the sum
/// over every hour equals the drop between the matched windows times the after hours.
fn saved_running(
    before: &[(u64, Window)],
    after: &[(u64, Window)],
    day_start_ms: u64,
) -> Vec<(u64, f64)> {
    let Some((all, slots)) = before_slots(before, day_start_ms) else {
        return Vec::new();
    };
    let mut total = 0.0;
    after
        .iter()
        .map(|(at, a)| {
            let b = slots[hour_of_day(*at, day_start_ms)].unwrap_or(all);
            total += (b.cpu_secs_per_hour - a.cpu_secs_per_hour) * a.hours;
            (*at, total)
        })
        .collect()
}

/// Whether a folder was kept out at `t`, from the `Applied` / `Disabled` marks, when
/// any `Applied` mark is at or before `t`; `None` for older logs without them.
fn kept_by_marks(lines: &[Line], t: u64) -> Option<bool> {
    let mut state = None;
    for l in lines {
        match *l {
            Line::Applied { at_ms, kept, .. } if at_ms <= t => state = Some(kept),
            Line::Disabled { at_ms } if at_ms <= t && state.is_some() => state = Some(false),
            _ => {}
        }
    }
    state
}

/// The spans Spotlight settles in: after each apply that settles it
/// ([`apply_settles`]) and each turn-off, and, for logs without `Applied` marks, after
/// the first kept hour.
fn settle_spans(lines: &[Line], kept_since_ms: Option<u64>) -> Vec<(u64, u64)> {
    let mut starts = Vec::new();
    let mut was_kept = false;
    for l in lines {
        match *l {
            Line::Applied {
                at_ms,
                kept,
                included,
            } => {
                if apply_settles(was_kept, kept, included) {
                    starts.push(at_ms);
                }
                was_kept = kept;
            }
            Line::Disabled { at_ms } => {
                starts.push(at_ms);
                // Off keeps nothing out, whether or not an apply mark follows.
                was_kept = false;
            }
            _ => {}
        }
    }
    if let Some(k) = kept_since_ms {
        let marked = lines.iter().any(|l| {
            matches!(*l, Line::Applied { at_ms, .. }
                if at_ms + HOUR_MS >= k && at_ms < k + HOUR_MS)
        });
        if !marked {
            starts.push(k);
        }
    }
    starts
        .into_iter()
        .map(|s| (s, s.saturating_add(SETTLE_MS)))
        .collect()
}

/// The impact box for `range`, from the log, powerlog's hours (`cpu`, when it could be
/// read), and the latest reading. `cores` is the machine's logical core count.
///
/// Each hour takes its CPU from powerlog when powerlog covers it, else from the
/// samples; memory always comes from the samples. "After" starts with the first hour a
/// folder was kept out; hours before that (or while nothing is kept out) are "before",
/// since Spotlight had not changed. Hours overlapping Spotlight's settling time after a
/// change of the list ([`SETTLE_MS`]) count in neither. Once there are after hours,
/// before's CPU is matched to their hours of the day ([`matched_before`]). `day_start_ms` is local
/// midnight, which the caller supplies; `Today` counts hours at or after it.
#[must_use]
#[allow(clippy::too_many_lines)] // one pass over the hours; split, it only scatters
pub fn summarize(
    lines: &[Line],
    range: ImpactRange,
    now_ms: u64,
    day_start_ms: u64,
    now: Option<Sample>,
    cores: u32,
    cpu: Option<&[CpuHour]>,
) -> Impact {
    let mut enabled_at_ms = None;
    for l in lines {
        match l {
            Line::Enabled { at_ms } => enabled_at_ms = Some(*at_ms),
            Line::Disabled { .. } => enabled_at_ms = None,
            Line::Hour { .. } | Line::Applied { .. } => {}
        }
    }
    let cutoff = match range {
        ImpactRange::Today => day_start_ms,
        ImpactRange::Week => now_ms.saturating_sub(7 * DAY_MS),
        ImpactRange::Month => now_ms.saturating_sub(30 * DAY_MS),
        ImpactRange::Total => 0,
    };
    let series_cutoff = match range {
        ImpactRange::Total => now_ms.saturating_sub(90 * DAY_MS),
        _ => cutoff,
    };
    let kept_since_ms = enabled_at_ms.and_then(|t| {
        let from = t - t % HOUR_MS;
        lines
            .iter()
            .filter_map(|l| match *l {
                Line::Hour {
                    at_ms,
                    enabled: true,
                    ..
                } if at_ms >= from => Some(at_ms),
                Line::Applied {
                    at_ms, kept: true, ..
                } if at_ms >= t => Some(at_ms - at_ms % HOUR_MS),
                _ => None,
            })
            .min()
    });
    let settles = settle_spans(lines, kept_since_ms);
    let settle_until_ms = settles
        .iter()
        .map(|&(_, end)| end)
        .max()
        .filter(|&end| end > now_ms);
    let (before_from, before_to) = match kept_since_ms {
        Some(k) => (k.saturating_sub(30 * DAY_MS), k),
        None => (cutoff, u64::MAX),
    };

    let mut rows: std::collections::BTreeMap<u64, Row> = std::collections::BTreeMap::new();
    for l in lines {
        if let Line::Hour {
            at_ms,
            enabled,
            window,
            skipped_changes,
            ..
        } = *l
        {
            let r = rows.entry(at_ms - at_ms % HOUR_MS).or_default();
            // Samples carry memory for every sampled hour (older logs lack the field).
            r.sampled.push(Window {
                mem_hours: window.hours,
                ..window
            });
            r.sampled_kept |= enabled;
            r.skipped = r.skipped.saturating_add(skipped_changes);
        }
    }
    for h in cpu.unwrap_or_default() {
        if h.covered_secs >= MIN_LOG_SECS && h.at_ms < now_ms {
            rows.entry(h.at_ms).or_default().log = Some(*h);
        }
    }

    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut skipped = 0u64;
    let mut series = Vec::new();
    let mut history_from_ms: Option<u64> = None;
    for (&at, r) in &rows {
        let kept = if r.sampled.is_empty() {
            kept_by_marks(lines, at).unwrap_or_else(|| kept_since_ms.is_some_and(|k| at >= k))
        } else {
            r.sampled_kept
        };
        let w = r.window();
        let settling = settles
            .iter()
            .any(|&(start, end)| at < end && at + HOUR_MS > start);
        if at >= series_cutoff {
            series.push(Point {
                at_ms: at,
                hours: w.hours,
                cpu_avg: w.cpu_avg,
                cpu_peak: w.cpu_peak,
                rss_avg_mb: w.rss_avg_mb,
                rss_peak_mb: w.rss_peak_mb,
                kept,
                memory: w.mem_hours > 0.0,
                settling,
                saved_secs: None,
            });
        }
        // Kept hours of an earlier run (before the latest turn-on) are in neither window.
        let after_hour = kept && kept_since_ms.is_some_and(|k| at >= k) && at >= cutoff;
        if after_hour {
            skipped = skipped.saturating_add(r.skipped);
        }
        let counted = if settling {
            false
        } else if after_hour {
            after.push((at, w));
            true
        } else if !kept && at >= before_from && at < before_to {
            before.push((at, w));
            true
        } else {
            false
        };
        if counted && r.log.is_some() && history_from_ms.is_none() {
            history_from_ms = Some(at);
        }
    }
    let running = saved_running(&before, &after, day_start_ms);
    for p in &mut series {
        if let Ok(i) = running.binary_search_by_key(&p.at_ms, |&(at, _)| at) {
            p.saved_secs = Some(running[i].1.max(0.0));
        }
    }
    let before = matched_before(&before, &after, day_start_ms);
    let after = (!after.is_empty()).then(|| combine(after.iter().map(|(_, w)| w)));
    let comparable = before
        .zip(after)
        .is_some_and(|(b, a)| b.hours >= MIN_COMPARE_HOURS && a.hours >= MIN_COMPARE_HOURS);
    let memory_comparable = before
        .zip(after)
        .is_some_and(|(b, a)| b.mem_hours > 0.0 && a.mem_hours >= MIN_MEMORY_HOURS);
    // The running total's end, so the headline and the chart agree.
    let cpu_saved_secs = before
        .zip(after)
        .map(|_| running.last().map_or(0.0, |&(_, t)| t).max(0.0));
    Impact {
        range,
        enabled_at_ms,
        before,
        skipped_changes: kept_since_ms.is_some().then_some(skipped),
        after,
        now,
        cpu_saved_secs,
        kept_since_ms,
        cores,
        comparable,
        min_hours: MIN_COMPARE_HOURS,
        series,
        changes_by_hour: Vec::new(),
        cpu_source: if history_from_ms.is_some() {
            CpuSource::Powerlog
        } else {
            CpuSource::Samples
        },
        history_from_ms,
        memory_comparable,
        settle_until_ms,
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

/// Like [`changes_since`], also bucketing each changed file's mtime into 24 hourly
/// buckets starting at `hour0_ms` (files outside them count only in the total).
fn walk_changes(
    folder: &Path,
    since: SystemTime,
    max_entries: usize,
    hour0_ms: u64,
) -> Option<(u64, Vec<u64>)> {
    let root = fs::read_dir(folder).ok()?;
    let mut stack = vec![root];
    let mut seen = 0usize;
    let mut changed = 0u64;
    let mut buckets = vec![0u64; CHURN_HOURS];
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
            } else if kind.is_file() {
                let Some(t) = entry.metadata().and_then(|m| m.modified()).ok() else {
                    continue;
                };
                if t < since {
                    continue;
                }
                changed += 1;
                let ms = t
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .and_then(|d| u64::try_from(d.as_millis()).ok())
                    .unwrap_or(0);
                if ms >= hour0_ms {
                    let i = usize::try_from((ms - hour0_ms) / HOUR_MS).unwrap_or(usize::MAX);
                    if let Some(b) = buckets.get_mut(i) {
                        *b += 1;
                    }
                }
            }
        }
    }
    Some((changed, buckets))
}

/// Files changed over the last 24 hours in each measured folder (`churn.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Churn {
    /// When it was measured, ms since the Unix epoch.
    pub at_ms: u64,
    /// Folder path → files changed in the 24 hours before `at_ms`.
    pub folders: std::collections::BTreeMap<String, u64>,
    /// Folder path → files changed per hour: 24 buckets, oldest first; the last is
    /// the current, partial hour. Bucket `i` covers `[hour0 + i * HOUR, + HOUR)` with
    /// `hour0` = the hour of `at_ms` minus 23 hours. Absent in older files.
    #[serde(default)]
    pub hourly: std::collections::BTreeMap<String, Vec<u64>>,
}

/// Hourly buckets per churn measurement.
const CHURN_HOURS: usize = 24;

/// Start of the oldest hourly bucket for a measurement taken at `at_ms`.
fn hour0_ms(at_ms: u64) -> u64 {
    (at_ms - at_ms % HOUR_MS).saturating_sub((CHURN_HOURS as u64 - 1) * HOUR_MS)
}

/// Files changed per hour over the last 24 hours: 24 entries, oldest first. `all` sums
/// every folder, `kept` those for which `kept(path)` is true. Empty when the churn has
/// no hourly data (an older file, or nothing measured).
#[must_use]
pub fn changes_by_hour(churn: &Churn, kept: &dyn Fn(&str) -> bool) -> Vec<ChangeHour> {
    if churn.hourly.is_empty() {
        return Vec::new();
    }
    let hour0 = hour0_ms(churn.at_ms);
    let mut out: Vec<ChangeHour> = (0..CHURN_HOURS as u64)
        .map(|i| ChangeHour {
            at_ms: hour0 + i * HOUR_MS,
            all: 0,
            kept: 0,
        })
        .collect();
    for (path, buckets) in &churn.hourly {
        let is_kept = kept(path);
        for (slot, n) in out.iter_mut().zip(buckets) {
            slot.all = slot.all.saturating_add(*n);
            if is_kept {
                slot.kept = slot.kept.saturating_add(*n);
            }
        }
    }
    out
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
    let hour0 = hour0_ms(now_ms);
    let found = std::sync::Mutex::new(std::collections::BTreeMap::new());
    std::thread::scope(|scope| {
        for _ in 0..MAX_CHURN_THREADS.min(folders.len()) {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(folder) = folders.get(i) else {
                    break;
                };
                if let Some(r) = walk_changes(folder, since, CHURN_MAX_ENTRIES, hour0) {
                    if let Ok(mut map) = found.lock() {
                        map.insert(folder.to_string_lossy().into_owned(), r);
                    }
                }
            });
        }
    });
    let found = found.into_inner().unwrap_or_default();
    let mut churn = Churn {
        at_ms: now_ms,
        ..Churn::default()
    };
    for (path, (n, buckets)) in found {
        churn.folders.insert(path.clone(), n);
        churn.hourly.insert(path, buckets);
    }
    churn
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
                mem_hours: hours,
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
            hour(on - 2 * DAY_MS, false, 20.0, 3.0, 0),
            hour(on - DAY_MS, false, 40.0, 3.0, 0),
            Line::Enabled { at_ms: on },
            Line::Applied {
                at_ms: on,
                kept: true,
                included: None,
            },
            hour(on + DAY_MS, true, 10.0, 3.0, 5),
            hour(now - HOUR_MS, true, 30.0, 3.0, 7),
        ];
        let i = summarize(&lines, ImpactRange::Total, now, 0, None, 8, None);
        assert_eq!(i.enabled_at_ms, Some(on));
        let b = i.before.unwrap();
        assert!((b.hours - 6.0).abs() < 1e-9);
        assert!((b.cpu_avg - 30.0).abs() < 1e-9);
        assert!((b.cpu_peak - 80.0).abs() < 1e-9);
        let a = i.after.unwrap();
        assert!((a.hours - 6.0).abs() < 1e-9);
        assert!((a.cpu_avg - 20.0).abs() < 1e-9);
        assert!((a.cpu_secs_per_hour - 200.0).abs() < 1e-9);
        assert_eq!(i.skipped_changes, Some(12));
        assert!(i.comparable);
        // Kept since the apply's hour; its settling time is not in the window.
        assert_eq!((i.cores, i.kept_since_ms), (8, Some(on)));
        assert_eq!(i.cpu_source, CpuSource::Samples);
        assert!(i.memory_comparable && i.settle_until_ms.is_none());
        let saved = (b.cpu_secs_per_hour - a.cpu_secs_per_hour) * a.hours;
        assert!(saved > 0.0);
        assert!((i.cpu_saved_secs.unwrap() - saved).abs() < 1e-9);
        let w = summarize(&lines, ImpactRange::Week, now, 0, None, 8, None);
        assert!((w.after.unwrap().hours - 3.0).abs() < 1e-9);
        assert_eq!(w.skipped_changes, Some(7));
    }

    #[test]
    fn kept_since_is_the_first_kept_hour() {
        let now = 100 * DAY_MS;
        let on = now - 10 * DAY_MS;
        let lines = vec![
            hour(on - 5 * HOUR_MS, true, 1.0, 1.0, 0), // an earlier run, before this on
            Line::Enabled { at_ms: on + 5 },
            hour(on, false, 10.0, 1.0, 0),
            hour(on + HOUR_MS, false, 10.0, 1.0, 0),
            hour(on + 2 * HOUR_MS, true, 5.0, 1.0, 0),
            hour(on + 3 * HOUR_MS, true, 5.0, 1.0, 0),
        ];
        let i = summarize(&lines, ImpactRange::Total, now, 0, None, 4, None);
        assert_eq!(i.kept_since_ms, Some(on + 2 * HOUR_MS));
        assert!((i.before.unwrap().hours - 2.0).abs() < 1e-9);
        let off = summarize(&lines[..1], ImpactRange::Total, now, 0, None, 4, None);
        assert_eq!(off.kept_since_ms, None);
    }

    #[test]
    fn on_but_nothing_kept_counts_as_before() {
        let now = 100 * DAY_MS;
        let on = now - 2 * DAY_MS;
        let lines = vec![
            hour(on - DAY_MS, false, 10.0, 1.0, 0),
            Line::Enabled { at_ms: on },
            hour(on + HOUR_MS, false, 30.0, 1.0, 0),
        ];
        let i = summarize(&lines, ImpactRange::Week, now, 0, None, 4, None);
        assert_eq!(i.enabled_at_ms, Some(on));
        assert_eq!(i.kept_since_ms, None);
        assert!((i.before.unwrap().hours - 2.0).abs() < 1e-9);
        assert!(i.after.is_none() && !i.comparable);
    }

    #[test]
    fn comparable_needs_six_hours_each() {
        let now = 100 * DAY_MS;
        let on = now - 5 * DAY_MS;
        let mk = |after_hours: f64| {
            vec![
                hour(on - DAY_MS, false, 40.0, 6.0, 0),
                Line::Enabled { at_ms: on },
                Line::Applied {
                    at_ms: on,
                    kept: true,
                    included: None,
                },
                hour(on + 3 * HOUR_MS, true, 10.0, after_hours, 0),
            ]
        };
        let short = summarize(&mk(5.0), ImpactRange::Total, now, 0, None, 4, None);
        // Too short to compare, but an early estimate is there.
        assert!(!short.comparable && short.cpu_saved_secs.is_some());
        let settling = summarize(
            &mk(1.0)[..3],
            ImpactRange::Total,
            on + HOUR_MS,
            0,
            None,
            4,
            None,
        );
        // Kept out but nothing after yet: skipped changes start at zero, nothing saved.
        assert!(settling.after.is_none() && settling.cpu_saved_secs.is_none());
        assert_eq!(settling.skipped_changes, Some(0));
        assert!((short.min_hours - MIN_COMPARE_HOURS).abs() < 1e-9);
        let long = summarize(&mk(6.0), ImpactRange::Total, now, 0, None, 4, None);
        assert!(long.comparable && long.cpu_saved_secs.is_some());
    }

    #[test]
    fn series_merges_hours_and_caps_total() {
        let now = 200 * DAY_MS;
        let lines = vec![
            hour(now - 100 * DAY_MS, false, 9.0, 1.0, 0),
            hour(now - 2 * HOUR_MS, false, 10.0, 0.5, 0),
            hour(now - 2 * HOUR_MS, true, 30.0, 0.5, 0),
            hour(now - HOUR_MS, false, 4.0, 1.0, 0),
        ];
        let t = summarize(&lines, ImpactRange::Total, now, 0, None, 4, None);
        assert_eq!(t.series.len(), 2);
        let p = t.series[0];
        assert_eq!(p.at_ms, now - 2 * HOUR_MS);
        assert!(p.kept && (p.hours - 1.0).abs() < 1e-9);
        assert!((p.cpu_avg - 20.0).abs() < 1e-9);
        assert!((p.cpu_peak - 60.0).abs() < 1e-9);
        assert!(!t.series[1].kept);
        let w = summarize(&lines, ImpactRange::Week, now, 0, None, 4, None);
        assert_eq!(w.series.len(), 2);
    }

    #[test]
    fn old_impact_json_still_parses() {
        let old = r#"{"range":"week","enabled_at_ms":null,"before":null,"after":null,"skipped_changes":null,"now":null}"#;
        let i: Impact = serde_json::from_str(old).unwrap();
        assert!(i.series.is_empty() && !i.comparable && i.cores == 0);
        let line = r#"{"kind":"hour","at_ms":3600000,"enabled":true,"samples":2,"window":{"hours":0.03,"cpu_avg":1.0,"cpu_peak":2.0,"rss_avg_mb":3.0,"rss_peak_mb":4.0,"cpu_secs_per_hour":5.0},"skipped_changes":0}"#;
        assert!(serde_json::from_str::<Line>(line).is_ok());
    }

    #[test]
    fn cores_is_at_least_one() {
        assert!(logical_cores() >= 1);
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
        let m = summarize(&lines, ImpactRange::Month, now, 0, None, 8, None);
        assert_eq!(m.enabled_at_ms, None);
        assert!((m.before.unwrap().cpu_avg - 20.0).abs() < 1e-9);
        assert!(m.after.is_none() && m.skipped_changes.is_none() && m.cpu_saved_secs.is_none());
        let w = summarize(&lines, ImpactRange::Week, now, 0, None, 8, None);
        assert!((w.before.unwrap().cpu_avg - 30.0).abs() < 1e-9);
        let e = summarize(
            &[],
            ImpactRange::Total,
            now,
            0,
            Some(Sample::default()),
            8,
            None,
        );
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

    #[test]
    fn today_counts_hours_since_midnight() {
        let now = 100 * DAY_MS + 9 * HOUR_MS;
        let midnight = 100 * DAY_MS;
        let lines = vec![
            Line::Enabled {
                at_ms: midnight - 2 * DAY_MS,
            },
            hour(midnight - 5 * HOUR_MS, false, 10.0, 1.0, 0),
            hour(midnight + HOUR_MS, false, 30.0, 1.0, 0),
            hour(midnight + 2 * HOUR_MS, true, 5.0, 1.0, 7),
            hour(midnight - 3 * HOUR_MS, true, 50.0, 1.0, 9),
        ];
        let t = summarize(&lines, ImpactRange::Today, now, midnight, None, 4, None);
        assert_eq!(t.range, ImpactRange::Today);
        // Kept since the earliest kept hour; before = hours before it.
        assert_eq!(t.kept_since_ms, Some(midnight - 3 * HOUR_MS));
        // Only the kept hour at/after midnight counts as after, and its changes.
        assert!((t.after.unwrap().hours - 1.0).abs() < 1e-9);
        assert_eq!(t.skipped_changes, Some(7));
        // The series holds only today's hours.
        assert_eq!(t.series.len(), 2);
        assert!(t.series.iter().all(|p| p.at_ms >= midnight));
        // Without kept folders the before window is cut at midnight too.
        let off = summarize(
            &lines[..3],
            ImpactRange::Today,
            now,
            midnight,
            None,
            4,
            None,
        );
        assert!((off.before.unwrap().cpu_avg - 30.0).abs() < 1e-9);
        assert!(off.after.is_none());
        // Week ignores the day start.
        let w = summarize(&lines, ImpactRange::Week, now, midnight, None, 4, None);
        assert_eq!(w.series.len(), 4);
        assert_eq!(
            serde_json::to_string(&ImpactRange::Today).unwrap(),
            "\"today\""
        );
    }

    fn log_hours(from: u64, to: u64, cpu_secs: f64) -> Vec<CpuHour> {
        (from / HOUR_MS..to / HOUR_MS)
            .map(|h| CpuHour {
                at_ms: h * HOUR_MS,
                covered_secs: 3600.0,
                cpu_secs,
                peak_pct: cpu_secs / 36.0 * 2.0,
            })
            .collect()
    }

    #[test]
    fn powerlog_fills_before_at_once() {
        let now = 100 * DAY_MS + HOUR_MS / 2;
        let on = now - HOUR_MS / 4;
        // One sampled hour (memory), three days of powerlog, the page just turned on.
        let lines = vec![
            hour(100 * DAY_MS, false, 1.0, 0.2, 0),
            Line::Enabled { at_ms: on },
        ];
        let log = log_hours(now - 3 * DAY_MS, now + HOUR_MS, 360.0);
        let i = summarize(&lines, ImpactRange::Week, now, 0, None, 4, Some(&log));
        let b = i.before.unwrap();
        assert!(b.hours >= 71.0, "{}", b.hours);
        assert!((b.cpu_secs_per_hour - 360.0).abs() < 1e-6);
        assert!((b.cpu_avg - 10.0).abs() < 1e-6);
        assert!((b.mem_hours - 0.2).abs() < 1e-9 && (b.rss_avg_mb - 1.0).abs() < 1e-9);
        assert_eq!(i.cpu_source, CpuSource::Powerlog);
        assert_eq!(i.history_from_ms, Some(log[0].at_ms));
        assert!(i.after.is_none() && !i.comparable && !i.memory_comparable);
        assert_eq!(i.series.iter().filter(|p| p.memory).count(), 1);
        // Without powerlog: the samples alone.
        let s = summarize(&lines, ImpactRange::Week, now, 0, None, 4, None);
        assert!((s.before.unwrap().hours - 0.2).abs() < 1e-9);
        assert_eq!(
            (s.cpu_source, s.history_from_ms),
            (CpuSource::Samples, None)
        );
    }

    #[test]
    fn powerlog_after_leaves_out_the_settling_hours() {
        let applied = 100 * DAY_MS + 10 * HOUR_MS + 5 * 60_000;
        let now = applied + 9 * HOUR_MS;
        let mut lines = vec![
            hour(applied - applied % HOUR_MS - HOUR_MS, false, 50.0, 1.0, 0),
            Line::Enabled {
                at_ms: applied - 60_000,
            },
            Line::Applied {
                at_ms: applied,
                kept: true,
                included: None,
            },
        ];
        // The sampler wrote kept hours from the third hour on.
        for k in 3..9 {
            lines.push(hour(
                applied - applied % HOUR_MS + k * HOUR_MS,
                true,
                5.0,
                1.0,
                1,
            ));
        }
        let mut log = log_hours(applied - 2 * DAY_MS, applied - applied % HOUR_MS, 720.0);
        log.extend(log_hours(applied - applied % HOUR_MS, now, 180.0));
        let i = summarize(&lines, ImpactRange::Total, now, 0, None, 4, Some(&log));
        assert_eq!(i.kept_since_ms, Some(applied - applied % HOUR_MS));
        let (b, a) = (i.before.unwrap(), i.after.unwrap());
        assert!((b.cpu_secs_per_hour - 720.0).abs() < 1e-6);
        assert!((a.cpu_secs_per_hour - 180.0).abs() < 1e-6);
        // 10:00, 11:00, 12:00 overlap 10:05–12:05; 13:00 to 18:00 count.
        assert!((a.hours - 6.0).abs() < 1e-6, "{}", a.hours);
        assert!(i.comparable && i.memory_comparable);
        assert!((i.cpu_saved_secs.unwrap() - 540.0 * a.hours).abs() < 1e-6);
        assert_eq!(i.series.iter().filter(|p| p.settling).count(), 3);
        assert!(i.settle_until_ms.is_none());
        let early = summarize(
            &lines[..3],
            ImpactRange::Total,
            applied + HOUR_MS,
            0,
            None,
            4,
            Some(&log),
        );
        assert_eq!(early.settle_until_ms, Some(applied + SETTLE_MS));
        assert!(early.after.is_none());
    }

    #[test]
    fn before_is_matched_to_the_after_hours_of_day() {
        let midnight = 100 * DAY_MS;
        // Before: nights cost 0, 10:00 costs 1000 CPU s/hour, on three days.
        let mut lines = Vec::new();
        for d in 1..=3 {
            let day = midnight - d * DAY_MS;
            lines.push(hour(day + 2 * HOUR_MS, false, 0.0, 1.0, 0));
            lines.push(hour(day + 10 * HOUR_MS, false, 100.0, 1.0, 0));
        }
        lines.push(Line::Enabled { at_ms: midnight });
        lines.push(Line::Applied {
            at_ms: midnight,
            kept: true,
            included: None,
        });
        lines.push(hour(midnight + 10 * HOUR_MS, true, 50.0, 1.0, 0));
        let now = midnight + 11 * HOUR_MS;
        let i = summarize(&lines, ImpactRange::Total, now, midnight, None, 4, None);
        let b = i.before.unwrap();
        // Matched: only the 10:00 hours (1000 s), not the plain average (500 s).
        assert!((b.cpu_secs_per_hour - 1000.0).abs() < 1e-9);
        assert!((b.cpu_avg - 100.0).abs() < 1e-9);
        assert!((b.hours - 6.0).abs() < 1e-9 && (b.rss_avg_mb - 50.0).abs() < 1e-9);
        // An after hour of day the before lacks falls back to the whole average.
        lines.push(hour(midnight + 5 * HOUR_MS, true, 50.0, 1.0, 0));
        let i = summarize(&lines, ImpactRange::Total, now, midnight, None, 4, None);
        assert!((i.before.unwrap().cpu_secs_per_hour - 750.0).abs() < 1e-9);
        assert_eq!(hour_of_day(midnight - HOUR_MS, midnight + 3 * HOUR_MS), 20);
    }

    #[test]
    fn marks_decide_hours_without_samples() {
        let t = 100 * DAY_MS;
        let lines = vec![
            Line::Disabled { at_ms: t - DAY_MS }, // an older log: no Applied yet
            Line::Applied {
                at_ms: t,
                kept: true,
                included: None,
            },
            Line::Disabled {
                at_ms: t + 5 * HOUR_MS,
            },
        ];
        assert_eq!(kept_by_marks(&lines, t - HOUR_MS), None);
        assert_eq!(kept_by_marks(&lines, t + HOUR_MS), Some(true));
        assert_eq!(kept_by_marks(&lines, t + 6 * HOUR_MS), Some(false));
        let spans = settle_spans(&lines, None);
        assert_eq!(spans.len(), 3);
        assert!(spans.contains(&(t, t + SETTLE_MS)));
    }

    #[test]
    fn applied_marks_and_early_close() {
        let dir = tempfile::tempdir().unwrap();
        let f = file(dir.path());
        mark_applied(&f, 7, true, 0).unwrap();
        assert_eq!(
            load(&f),
            vec![Line::Applied {
                at_ms: 7,
                kept: true,
                included: Some(0),
            }]
        );
        let mut r = Recorder::new(f.clone());
        let s = Sample {
            at_ms: 3 * HOUR_MS + 10,
            ..Sample::default()
        };
        r.push(s, false, 0).unwrap();
        r.close_if_changed(false).unwrap();
        assert_eq!(load(&f).len(), 1);
        r.close_if_changed(true).unwrap();
        let lines = load(&f);
        assert_eq!(lines.len(), 2);
        assert!(
            matches!(lines[1], Line::Hour { enabled: false, window, .. } if window.mem_hours > 0.0)
        );
        r.close_if_changed(true).unwrap();
        assert_eq!(load(&f).len(), 2);
    }

    #[test]
    fn only_applies_that_start_stop_or_put_back_settle() {
        assert!(apply_settles(false, true, None));
        assert!(apply_settles(true, false, Some(0)));
        assert!(apply_settles(true, true, Some(1)));
        assert!(!apply_settles(true, true, Some(0)));
        assert!(!apply_settles(true, true, None));
        let t = 100 * DAY_MS;
        let lines = vec![
            Line::Applied {
                at_ms: t,
                kept: true,
                included: Some(0),
            },
            // One more folder kept out: no settling.
            Line::Applied {
                at_ms: t + 5 * HOUR_MS,
                kept: true,
                included: Some(0),
            },
            // A folder put back: Spotlight reads it again.
            Line::Applied {
                at_ms: t + 9 * HOUR_MS,
                kept: true,
                included: Some(1),
            },
        ];
        let spans = settle_spans(&lines, Some(t));
        assert_eq!(
            spans,
            vec![
                (t, t + SETTLE_MS),
                (t + 9 * HOUR_MS, t + 9 * HOUR_MS + SETTLE_MS)
            ]
        );
        // A turn-off with nothing to take out writes no Applied mark; the next turn-on
        // still settles.
        let off = t + 20 * HOUR_MS;
        let on = t + 30 * HOUR_MS;
        let mut more = lines.clone();
        more.push(Line::Disabled { at_ms: off });
        more.push(Line::Applied {
            at_ms: on,
            kept: true,
            included: Some(0),
        });
        let spans = settle_spans(&more, Some(t));
        assert!(spans.contains(&(off, off + SETTLE_MS)));
        assert!(spans.contains(&(on, on + SETTLE_MS)));
    }

    #[test]
    fn kept_hours_of_an_earlier_run_are_in_neither_window() {
        let now = 100 * DAY_MS;
        let old = now - 10 * DAY_MS;
        let on = now - DAY_MS;
        let lines = vec![
            Line::Enabled { at_ms: old },
            Line::Applied {
                at_ms: old,
                kept: true,
                included: Some(0),
            },
            hour(old + 5 * HOUR_MS, true, 99.0, 1.0, 50),
            Line::Disabled {
                at_ms: old + DAY_MS,
            },
            Line::Applied {
                at_ms: old + DAY_MS,
                kept: false,
                included: Some(1),
            },
            hour(on - 5 * HOUR_MS, false, 40.0, 1.0, 0),
            Line::Enabled { at_ms: on },
            Line::Applied {
                at_ms: on,
                kept: true,
                included: Some(0),
            },
            hour(on + 5 * HOUR_MS, true, 10.0, 1.0, 3),
        ];
        let i = summarize(&lines, ImpactRange::Total, now, 0, None, 4, None);
        let a = i.after.unwrap();
        assert!((a.hours - 1.0).abs() < 1e-9 && (a.cpu_avg - 10.0).abs() < 1e-9);
        assert_eq!(i.skipped_changes, Some(3));
        // Turned off: nothing is "after", whatever older runs kept out.
        let off = summarize(&lines[..6], ImpactRange::Total, now, 0, None, 4, None);
        assert!(off.after.is_none() && off.cpu_saved_secs.is_none());
    }

    #[test]
    fn open_hour_is_readable_and_flushed() {
        let dir = tempfile::tempdir().unwrap();
        let f = file(dir.path());
        let mut r = Recorder::new(f.clone());
        assert!(r.open_line().is_none());
        r.push(smp(5 * HOUR_MS, 1.0, 1024, 10.0), true, 2).unwrap();
        r.push(smp(5 * HOUR_MS + 60_000, 3.0, 1024, 11.0), true, 2)
            .unwrap();
        let Some(Line::Hour { samples, .. }) = r.open_line() else {
            panic!("no open line");
        };
        assert_eq!(samples, 2);
        assert!(load(&f).is_empty());
        r.flush().unwrap();
        assert_eq!(load(&f).len(), 1);
        assert!(r.open_line().is_none());
        r.flush().unwrap();
        assert_eq!(load(&f).len(), 1);
    }

    #[test]
    fn cpu_rate_skips_gaps_between_samples() {
        let dir = tempfile::tempdir().unwrap();
        let f = file(dir.path());
        let mut r = Recorder::new(f.clone());
        let h = 7 * HOUR_MS;
        // 6 CPU seconds in the first minute, then 40 minutes asleep (1 CPU second), then
        // 6 more in a minute: 12 s over 2 awake minutes, not 13 s over 42 minutes.
        r.push(smp(h, 10.0, 1024, 100.0), true, 0).unwrap();
        r.push(smp(h + 60_000, 10.0, 1024, 106.0), true, 0).unwrap();
        r.push(smp(h + 41 * 60_000, 10.0, 1024, 107.0), true, 0)
            .unwrap();
        r.push(smp(h + 42 * 60_000, 10.0, 1024, 113.0), true, 0)
            .unwrap();
        let Some(Line::Hour { window, .. }) = r.open_line() else {
            panic!("no open line");
        };
        assert!((window.cpu_secs_per_hour - 12.0 / 120.0 * 3600.0).abs() < 1e-6);
    }

    #[test]
    fn saved_series_runs_up_to_the_headline() {
        let midnight = 100 * DAY_MS;
        let mut lines = Vec::new();
        for d in 1..=3 {
            let day = midnight - d * DAY_MS;
            lines.push(hour(day + 9 * HOUR_MS, false, 20.0, 1.0, 0));
            lines.push(hour(day + 10 * HOUR_MS, false, 2.0, 1.0, 0));
        }
        lines.push(Line::Enabled { at_ms: midnight });
        lines.push(Line::Applied {
            at_ms: midnight,
            kept: true,
            included: Some(0),
        });
        // 09:00 saves (200 - 50) s; 10:00 costs (100 - 20) s more than before.
        lines.push(hour(midnight + 9 * HOUR_MS, true, 5.0, 1.0, 0));
        lines.push(hour(midnight + 10 * HOUR_MS, true, 10.0, 1.0, 0));
        let now = midnight + 11 * HOUR_MS;
        let i = summarize(&lines, ImpactRange::Total, now, midnight, None, 4, None);
        let saved: Vec<f64> = i.series.iter().filter_map(|p| p.saved_secs).collect();
        assert_eq!(saved.len(), 2);
        assert!((saved[0] - 150.0).abs() < 1e-9);
        assert!((saved[1] - 70.0).abs() < 1e-9);
        assert!((i.cpu_saved_secs.unwrap() - 70.0).abs() < 1e-9);
        // Before hours carry no running total.
        assert!(i
            .series
            .iter()
            .filter(|p| !p.kept)
            .all(|p| p.saved_secs.is_none()));
    }

    #[test]
    fn old_churn_json_still_parses() {
        let c: Churn = serde_json::from_str(r#"{"at_ms":5,"folders":{"/a":2}}"#).unwrap();
        assert!(c.hourly.is_empty());
        assert!(changes_by_hour(&c, &|_| true).is_empty());
    }

    #[test]
    fn changes_by_hour_sums_all_and_kept() {
        let at = 50 * HOUR_MS + 1234;
        let mut c = Churn {
            at_ms: at,
            ..Churn::default()
        };
        let mut a = vec![0u64; 24];
        a[0] = 1;
        a[23] = 4;
        let mut b = vec![0u64; 24];
        b[23] = 2;
        c.hourly.insert("/a".into(), a);
        c.hourly.insert("/b".into(), b);
        let h = changes_by_hour(&c, &|p| p == "/a");
        assert_eq!(h.len(), 24);
        assert_eq!(h[0].at_ms, 27 * HOUR_MS);
        assert_eq!(h[23].at_ms, 50 * HOUR_MS);
        assert_eq!((h[0].all, h[0].kept), (1, 1));
        assert_eq!((h[23].all, h[23].kept), (6, 4));
        assert_eq!(
            serde_json::to_string(&h[0]).unwrap(),
            r#"{"at_ms":97200000,"all":1,"kept":1}"#
        );
    }

    #[test]
    fn measure_churn_buckets_by_hour() {
        let a = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        touch(&a.path().join("n"), now);
        touch(&a.path().join("o"), now - Duration::from_secs(5 * 3600));
        touch(&a.path().join("old"), now - Duration::from_secs(3 * 86_400));
        let now_ms = super::super::now_ms();
        let c = measure_churn(&[a.path().to_path_buf()], now_ms);
        let key = a.path().to_string_lossy().into_owned();
        let b = &c.hourly[&key];
        assert_eq!(b.len(), 24);
        assert_eq!(b.iter().sum::<u64>(), c.folders[&key]);
        assert_eq!(c.folders[&key], 2);
        assert_eq!(b[23], 1);
    }
}
