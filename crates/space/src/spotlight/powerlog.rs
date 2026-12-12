//! Spotlight's CPU history from the energy log macOS keeps itself (powerlog), so the
//! impact box has a "before" the moment the page is turned on instead of after hours
//! of sampling.
//!
//! powerlog records, per launchd coalition and interval (5 to 45 minutes), the CPU
//! seconds the coalition used. The database is world-readable; it is opened read-only
//! through `/usr/bin/sqlite3` (immutable only as a fallback, since immutable skips the
//! write-ahead log that holds the newest hours), with a fixed query whose only inputs
//! are two numbers. Per interval only two sums leave the query: the Spotlight
//! coalitions' CPU, and every coalition's CPU together, which tells an interval the Mac
//! slept through (powerlog keeps writing during maintenance wakes) from one it was
//! awake for; no other app's row leaves the query. The format is Apple's and undocumented, so every failure (no
//! file, no table, a column renamed, a value that does not parse) returns `None` and
//! the caller falls back to Yardmaster's own samples.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::Runner;

/// The current powerlog database.
pub const DB: &str = "/private/var/db/powerlog/Library/BatteryLife/CurrentPowerlog.PLSQL";
const SQLITE: &str = "/usr/bin/sqlite3";
const HOUR_MS: u64 = 3_600_000;
/// An interval longer than this most likely spans sleep or a gap in the log; it is
/// left out rather than spread over hours it may not cover.
const MAX_INTERVAL_MS: u64 = 2 * HOUR_MS;
/// More CPU per wall-clock second than this many cores means a unit changed.
const MAX_CORES: f64 = 256.0;
/// An interval in which the whole Mac used less CPU than this share of one core was
/// slept through (maintenance wakes only): it counts as not covered, so sleep does not
/// dilute Spotlight's averages. An awake Mac stays well above it.
const MIN_AWAKE_CORES: f64 = 0.05;

/// Spotlight's CPU during one clock hour, from powerlog.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct CpuHour {
    /// Start of the hour, ms since the Unix epoch.
    pub at_ms: u64,
    /// Seconds of the hour the log covers.
    pub covered_secs: f64,
    /// CPU seconds Spotlight's processes used in the covered part.
    pub cpu_secs: f64,
    /// The busiest interval touching the hour, in percent of one core.
    pub peak_pct: f64,
}

impl CpuHour {
    /// Average CPU over the covered part, percent of one core.
    #[must_use]
    pub fn cpu_pct(&self) -> f64 {
        if self.covered_secs > 0.0 {
            self.cpu_secs / self.covered_secs * 100.0
        } else {
            0.0
        }
    }
}

/// The query: one row per interval (start ms, end ms, Spotlight CPU seconds, every
/// coalition's CPU seconds). Every interval is listed, Spotlight's or not, so idle
/// intervals count as covered (unless the Mac slept through them).
fn query(since_ms: u64) -> String {
    let since_secs = since_ms / 1000;
    format!(
        "SELECT CAST(ROUND(timestamp * 1000) AS INTEGER), \
         CAST(ROUND(timestampEnd * 1000) AS INTEGER), \
         TOTAL(CASE WHEN LaunchdName LIKE 'com.apple.metadata.%' \
         OR LaunchdName LIKE 'com.apple.mdworker.%' \
         OR LaunchdName = 'com.apple.corespotlightd' THEN cpu_time END), \
         TOTAL(cpu_time) \
         FROM PLCoalitionAgent_EventInterval_CoalitionInterval \
         WHERE timestampEnd > {since_secs} \
         GROUP BY timestamp, timestampEnd ORDER BY timestamp;\n"
    )
}

/// Spotlight's CPU per hour from `since_ms` to `now_ms`, oldest first, from the
/// database at `db`; `None` when it cannot be read or does not look as expected.
#[must_use]
pub fn hours(runner: &dyn Runner, db: &Path, since_ms: u64, now_ms: u64) -> Option<Vec<CpuHour>> {
    if !db.is_file() {
        return None;
    }
    let sql = query(since_ms);
    // Read-only first: it reads the write-ahead log, where powerlog keeps its newest
    // intervals until a checkpoint (hours, at times). Immutable only when that fails.
    let out = MODES.iter().find_map(|mode| {
        let mut uri = OsString::from("file:");
        uri.push(db.as_os_str());
        uri.push(mode);
        let args: Vec<OsString> = vec![
            "-batch".into(),
            "-noheader".into(),
            "-list".into(),
            "-separator".into(),
            "|".into(),
            uri,
        ];
        runner
            .run(
                Path::new(SQLITE),
                &args,
                Some(sql.as_bytes()),
                Duration::from_secs(10),
            )
            .ok()
            .filter(super::Output::ok)
    })?;
    let intervals = parse(&out.stdout)?;
    let hours = spread(&intervals, since_ms, now_ms);
    (!hours.is_empty()).then_some(hours)
}

/// URI parameters tried in turn: read-only (with the write-ahead log), then read-only
/// and immutable (without it).
const MODES: [&str; 2] = ["?mode=ro", "?mode=ro&immutable=1"];

/// How far back [`recent`] reads: the 30 days "before" may reach, and a day more.
pub const HISTORY_MS: u64 = 31 * 24 * HOUR_MS;

/// Spotlight's CPU per hour over the last [`HISTORY_MS`] from the system's powerlog
/// ([`DB`]); `None` when it cannot be read.
#[must_use]
pub fn recent(runner: &dyn Runner, now_ms: u64) -> Option<Vec<CpuHour>> {
    hours(
        runner,
        Path::new(DB),
        now_ms.saturating_sub(HISTORY_MS),
        now_ms,
    )
}

/// One powerlog interval.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Interval {
    start: u64,
    end: u64,
    /// Spotlight's CPU seconds.
    cpu: f64,
    /// Every coalition's CPU seconds.
    all: f64,
}

/// `start|end|cpu|all` lines; `None` when any line does not parse or is out of bounds.
fn parse(text: &str) -> Option<Vec<Interval>> {
    let mut rows = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let mut f = line.split('|');
        let start = f.next()?.parse::<u64>().ok()?;
        let end = f.next()?.parse::<u64>().ok()?;
        let cpu = f.next()?.parse::<f64>().ok()?;
        let all = f.next()?.parse::<f64>().ok()?;
        let bad = |v: f64| !v.is_finite() || v < 0.0;
        if f.next().is_some() || bad(cpu) || bad(all) || all < cpu || end < start {
            return None;
        }
        rows.push(Interval {
            start,
            end,
            cpu,
            all,
        });
    }
    Some(rows)
}

/// Intervals spread over clock hours in proportion to their overlap; overlapping or
/// over-long intervals are trimmed or left out, and so are intervals the Mac slept
/// through ([`MIN_AWAKE_CORES`]).
#[allow(clippy::cast_precision_loss)] // ms spans are far below 2^52
fn spread(rows: &[Interval], since_ms: u64, now_ms: u64) -> Vec<CpuHour> {
    let mut by_hour: BTreeMap<u64, CpuHour> = BTreeMap::new();
    let mut covered_to = since_ms;
    for &Interval {
        start,
        end,
        cpu,
        all,
    } in rows
    {
        let len = end.saturating_sub(start);
        if len == 0 || len > MAX_INTERVAL_MS {
            continue;
        }
        let secs = len as f64 / 1000.0;
        let pct = cpu / secs * 100.0;
        if pct > MAX_CORES * 100.0 || all / secs < MIN_AWAKE_CORES {
            continue;
        }
        let from = start.max(covered_to);
        let to = end.min(now_ms);
        if to <= from {
            continue;
        }
        covered_to = to;
        let mut t = from;
        while t < to {
            let hour = t - t % HOUR_MS;
            let next = (hour + HOUR_MS).min(to);
            let part = (next - t) as f64;
            let h = by_hour.entry(hour).or_insert(CpuHour {
                at_ms: hour,
                ..CpuHour::default()
            });
            h.covered_secs += part / 1000.0;
            h.cpu_secs += cpu * part / len as f64;
            h.peak_pct = h.peak_pct.max(pct);
            t = next;
        }
    }
    by_hour.into_values().collect()
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::spotlight::run::fake::{ok, Fake};
    use crate::spotlight::Output;
    use std::io;

    const H: u64 = HOUR_MS;

    fn db() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("CurrentPowerlog.PLSQL");
        std::fs::write(&p, b"").unwrap();
        (dir, p)
    }

    /// A `start|end|cpu|all` line for an awake interval (the whole Mac busy enough).
    #[allow(clippy::cast_precision_loss)] // test interval lengths are far below 2^52 ms
    fn row(start: u64, end: u64, cpu: f64) -> String {
        let secs = (end - start) as f64 / 1000.0;
        format!("{start}|{end}|{cpu}|{}\n", cpu + secs)
    }

    #[test]
    fn spreads_intervals_over_hours() {
        let (_d, p) = db();
        // 30 min in hour 10 with 90 s of CPU, then 1 h straddling 10:30–11:30 with 360 s.
        let text = row(10 * H, 10 * H + H / 2, 90.0) + &row(10 * H + H / 2, 11 * H + H / 2, 360.0);
        let fake = Fake::new(move |_| ok(text.clone()));
        let hours = hours(&fake, &p, 0, 12 * H).unwrap();
        assert_eq!(hours.len(), 2);
        assert_eq!(hours[0].at_ms, 10 * H);
        assert!((hours[0].covered_secs - 3600.0).abs() < 1e-6);
        assert!((hours[0].cpu_secs - 270.0).abs() < 1e-6);
        assert!((hours[1].covered_secs - 1800.0).abs() < 1e-6);
        assert!((hours[1].cpu_secs - 180.0).abs() < 1e-6);
        // 90 s over 1800 s = 5 %; 360 s over 3600 s = 10 %.
        assert!((hours[0].peak_pct - 10.0).abs() < 1e-6);
        assert!((hours[0].cpu_pct() - 7.5).abs() < 1e-6);
    }

    #[test]
    fn intervals_the_mac_slept_through_are_not_covered() {
        let (_d, p) = db();
        // Awake 10:00–10:30; then 30 min the whole Mac used 20 CPU seconds in (about 1 %
        // of one core: asleep, maintenance wakes only); then awake again.
        let text = row(10 * H, 10 * H + H / 2, 60.0)
            + &format!("{}|{}|5|20\n", 10 * H + H / 2, 11 * H)
            + &row(11 * H, 11 * H + H / 4, 30.0);
        let fake = Fake::new(move |_| ok(text.clone()));
        let hours = hours(&fake, &p, 0, 12 * H).unwrap();
        assert_eq!(hours.len(), 2);
        assert!((hours[0].covered_secs - 1800.0).abs() < 1e-6);
        assert!((hours[0].cpu_secs - 60.0).abs() < 1e-6);
        assert!((hours[1].covered_secs - 900.0).abs() < 1e-6);
    }

    #[test]
    fn runs_sqlite_read_only_with_a_fixed_query() {
        let (_d, p) = db();
        let fake = Fake::new(|_| ok(row(H, 2 * H, 1.0)));
        let _ = hours(&fake, &p, 5 * H, 6 * H);
        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].program, Path::new(SQLITE));
        let uri = calls[0].args.last().unwrap();
        // Read-only, not immutable: immutable would skip the write-ahead log.
        assert!(
            uri.starts_with("file:/") && uri.ends_with("?mode=ro"),
            "{uri}"
        );
        let sql = calls[0].stdin.clone().unwrap();
        assert!(sql.contains(&format!("timestampEnd > {}", 5 * H / 1000)));
        assert!(sql.starts_with("SELECT") && !sql.contains("INSERT") && !sql.contains("ATTACH"));
    }

    #[test]
    fn falls_back_to_immutable_when_read_only_fails() {
        let (_d, p) = db();
        let fake = Fake::new(|call| {
            let uri = call.args.last().cloned().unwrap_or_default();
            if uri.ends_with("immutable=1") {
                ok(row(H, 2 * H, 36.0))
            } else {
                Ok(Output {
                    code: Some(1),
                    stdout: String::new(),
                    timed_out: false,
                })
            }
        });
        let hours = hours(&fake, &p, 0, 3 * H).unwrap();
        assert_eq!(hours.len(), 1);
        assert_eq!(fake.calls().len(), 2);
    }

    #[test]
    fn clips_to_the_bounds_and_skips_long_or_overlapping_intervals() {
        let (_d, p) = db();
        let text = row(H, H + 3 * H, 3600.0) // 3 h: left out
            + &row(5 * H, 6 * H, 10.0)
            + &row(5 * H + H / 2, 6 * H + H / 2, 10.0); // overlaps: only its new half counts
        let fake = Fake::new(move |_| ok(text.clone()));
        let hours = hours(&fake, &p, 5 * H, 7 * H).unwrap();
        assert_eq!(hours.len(), 2);
        assert!((hours[0].covered_secs - 3600.0).abs() < 1e-6);
        assert!((hours[1].covered_secs - 1800.0).abs() < 1e-6);
        assert!((hours[1].cpu_secs - 5.0).abs() < 1e-6);
        // Nothing after `now`.
        let fake = Fake::new(move |_| ok(row(5 * H, 6 * H, 60.0)));
        let hours = super::hours(&fake, &p, 0, 5 * H + H / 4).unwrap();
        assert!((hours[0].covered_secs - 900.0).abs() < 1e-6);
        assert!((hours[0].cpu_secs - 15.0).abs() < 1e-6);
    }

    #[test]
    fn any_surprise_means_no_history() {
        let (_d, p) = db();
        for text in [
            "", // nothing covered
            "1|2|3\n",
            "a|2|3|4\n",
            "1|2|3|4|5\n",
            "5|2|3|4\n",
            "1|2|-3|4\n",
            "1|2|NaN|4\n",
            "1|2|3|NaN\n",
            "1|2|3|1\n", // Spotlight above the whole Mac
        ] {
            let fake = Fake::new(move |_| ok(text));
            assert!(hours(&fake, &p, 0, u64::MAX).is_none(), "{text:?}");
        }
        // sqlite3 fails (no such table) or cannot run, in both modes.
        let fake = Fake::new(|_| {
            Ok(Output {
                code: Some(1),
                stdout: String::new(),
                timed_out: false,
            })
        });
        assert!(hours(&fake, &p, 0, u64::MAX).is_none());
        assert_eq!(fake.calls().len(), 2);
        let fake = Fake::new(|_| Err(io::Error::other("no sqlite3")));
        assert!(hours(&fake, &p, 0, u64::MAX).is_none());
        // No database: sqlite3 is not run (it would create one).
        let fake = Fake::new(|_| ok("1|2|3|4\n"));
        assert!(hours(&fake, Path::new("/nonexistent/x.PLSQL"), 0, u64::MAX).is_none());
        assert!(fake.calls().is_empty());
    }
}
