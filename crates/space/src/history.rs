//! Growth history: one point per local day with the bytes of every target and the
//! disk's totals, so Reclaim can show what grows. Stored in
//! `data_dir()/reclaim/history.jsonl`, one JSON object per line, oldest first; a day
//! keeps its latest measurement, and days older than [`KEEP_DAYS`] are dropped on
//! write (the file is rewritten whole, atomically). Nothing here reads the disk beyond
//! that file, and nothing leaves the machine.
//!
//! Days are `YYYY-MM-DD` strings in the user's time zone, made by the caller; the
//! bucket arithmetic below works on day numbers (days since 1970-01-01), so this crate
//! needs no calendar library.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::SpaceReport;

/// The file under the Reclaim state folder.
pub const HISTORY_FILE: &str = "history.jsonl";
/// Days of history kept, counted back from the newest point.
pub const KEEP_DAYS: i64 = 400;

/// One day's measurement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    /// Local day, `YYYY-MM-DD`.
    pub day: String,
    /// When the scan behind it started, Unix ms.
    pub at_ms: u64,
    /// The home volume's capacity, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_total: Option<u64>,
    /// Bytes free on it for the user, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_free: Option<u64>,
    /// Bytes per target id; targets with nothing are left out.
    #[serde(default)]
    pub targets: BTreeMap<String, u64>,
}

impl Point {
    /// The point for `report`, measured on local day `day`.
    #[must_use]
    pub fn of(report: &SpaceReport, day: &str) -> Self {
        Self {
            day: day.to_owned(),
            at_ms: report.measured_at_ms,
            disk_total: report.disk.as_ref().map(|d| d.total),
            disk_free: report.disk.as_ref().map(|d| d.available),
            targets: report
                .targets
                .iter()
                .filter(|t| t.total.bytes > 0)
                .map(|t| (t.id.to_owned(), t.total.bytes))
                .collect(),
        }
    }

    /// Bytes of every target in the point.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.targets.values().sum()
    }
}

/// The history file.
#[derive(Debug, Clone)]
pub struct History {
    path: PathBuf,
}

impl History {
    /// The history kept in `state_dir` (the Reclaim state folder).
    #[must_use]
    pub fn new(state_dir: &Path) -> Self {
        Self {
            path: state_dir.join(HISTORY_FILE),
        }
    }

    /// `data_dir()/reclaim/history.jsonl`, when the data folder is known.
    #[must_use]
    pub fn default_location() -> Option<Self> {
        Some(Self::new(
            &yardmaster_core::config::data_dir()?.join("reclaim"),
        ))
    }

    /// The file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Every point, oldest day first, one per day (the last line for a day wins). A
    /// missing file is an empty history; lines that do not parse are skipped.
    #[must_use]
    pub fn load(&self) -> Vec<Point> {
        self.load_strict().unwrap_or_default()
    }

    fn load_strict(&self) -> io::Result<Vec<Point>> {
        let bytes = match fs::read(&self.path) {
            Ok(b) => b,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err),
        };
        let mut by_day: BTreeMap<String, Point> = BTreeMap::new();
        for raw_line in bytes.split(|&b| b == b'\n') {
            let line = String::from_utf8_lossy(raw_line);
            if let Ok(p) = serde_json::from_str::<Point>(line.trim()) {
                if day_number(&p.day).is_some() {
                    by_day.insert(p.day.clone(), p);
                }
            }
        }
        Ok(by_day.into_values().collect())
    }

    /// Keep `point` as its day's measurement and drop days more than [`KEEP_DAYS`]
    /// before the newest day on file (later days are kept, never dropped). Returns
    /// `false` without writing when that day already holds this very measurement (same
    /// `at_ms`).
    ///
    /// # Errors
    ///
    /// Returns the I/O error when the existing history cannot be read or the folder or
    /// file cannot be written, or `InvalidInput` when `point.day` is not a `YYYY-MM-DD`
    /// day.
    pub fn record(&self, point: Point) -> io::Result<bool> {
        let Some(today) = day_number(&point.day) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a day: {}", point.day),
            ));
        };
        let mut points = self.load_strict()?;
        if points
            .iter()
            .any(|p| p.day == point.day && p.at_ms == point.at_ms)
        {
            return Ok(false);
        }
        // Points dated after this one stay (the time zone may have moved west); the
        // window counts back from the newest day on file.
        let newest = points
            .iter()
            .filter_map(|p| day_number(&p.day))
            .fold(today, i64::max);
        points.retain(|p| {
            p.day != point.day && day_number(&p.day).is_some_and(|n| newest - n < KEEP_DAYS)
        });
        points.push(point);
        points.sort_by(|a, b| a.day.cmp(&b.day));
        self.write(&points)?;
        Ok(true)
    }

    fn write(&self, points: &[Point]) -> io::Result<()> {
        let dir = self
            .path
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no folder"))?;
        fs::create_dir_all(dir)?;
        let mut text = String::new();
        for p in points {
            text.push_str(&serde_json::to_string(p).map_err(io::Error::other)?);
            text.push('\n');
        }
        let tmp = dir.join(format!(".{HISTORY_FILE}.{}.tmp", std::process::id()));
        let mut file = fs::File::create(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, &self.path).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
    }
}

/// How far back a growth view looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Span {
    /// The last 30 days, one bucket per day.
    #[serde(rename = "30d")]
    Month,
    /// The last 13 weeks, one bucket per 7 days ending today.
    #[serde(rename = "90d")]
    Quarter,
    /// The last 12 calendar months, this one included.
    #[serde(rename = "1y")]
    Year,
}

impl Span {
    /// The first day the span covers, as a day number, for `today`.
    #[must_use]
    pub fn first_day(self, today: i64) -> i64 {
        match self {
            Self::Month => today - 29,
            Self::Quarter => today - 90,
            Self::Year => {
                let (y, m, _) = civil(today);
                let (y, m) = if m == 12 { (y, 1) } else { (y - 1, m + 1) };
                days_from_civil(y, m, 1)
            }
        }
    }
}

/// One bar of a growth view: its days and the last point inside them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bucket {
    /// First day covered, a day number.
    pub first: i64,
    /// Last day covered, a day number.
    pub last: i64,
    /// Index into the points of the newest point in these days, if any.
    pub point: Option<usize>,
}

/// The buckets of `span` ending on `today` (a day number), oldest first, each with
/// the newest point inside it. `points` must be oldest first, as [`History::load`]
/// returns them.
#[must_use]
pub fn buckets(points: &[Point], span: Span, today: i64) -> Vec<Bucket> {
    let ranges: Vec<(i64, i64)> = match span {
        Span::Month => (0..30).rev().map(|k| (today - k, today - k)).collect(),
        Span::Quarter => (0..13)
            .rev()
            .map(|k| (today - 7 * k - 6, today - 7 * k))
            .collect(),
        Span::Year => {
            let (mut y, mut m, _) = civil(today);
            let mut months = Vec::with_capacity(12);
            for _ in 0..12 {
                let first = days_from_civil(y, m, 1);
                let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
                let last = (days_from_civil(ny, nm, 1) - 1).min(today);
                months.push((first, last));
                (y, m) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
            }
            months.reverse();
            months
        }
    };
    let days: Vec<Option<i64>> = points.iter().map(|p| day_number(&p.day)).collect();
    ranges
        .into_iter()
        .map(|(first, last)| Bucket {
            first,
            last,
            point: days
                .iter()
                .rposition(|d| d.is_some_and(|d| d >= first && d <= last)),
        })
        .collect()
}

/// How one target's size changed between two points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Target id.
    pub id: String,
    /// Bytes at the earlier point (0 when it was not there).
    pub before: u64,
    /// Bytes at the newest point (0 when it is gone).
    pub after: u64,
}

impl Change {
    /// `after - before`, signed.
    #[must_use]
    pub fn delta(&self) -> i128 {
        i128::from(self.after) - i128::from(self.before)
    }
}

/// What changed from the first point on or after day number `since` to the newest
/// point: the index of that first point and every target whose size moved, largest
/// growth first. `None` with fewer than two points in that range.
#[must_use]
pub fn changes(points: &[Point], since: i64) -> Option<(usize, Vec<Change>)> {
    let from = points
        .iter()
        .position(|p| day_number(&p.day).is_some_and(|d| d >= since))?;
    let last = points.len().checked_sub(1)?;
    if from >= last {
        return None;
    }
    let (a, b) = (&points[from], &points[last]);
    let mut ids: Vec<&String> = a.targets.keys().chain(b.targets.keys()).collect();
    ids.sort();
    ids.dedup();
    let mut out: Vec<Change> = ids
        .into_iter()
        .map(|id| Change {
            id: id.clone(),
            before: a.targets.get(id).copied().unwrap_or(0),
            after: b.targets.get(id).copied().unwrap_or(0),
        })
        .filter(|c| c.before != c.after)
        .collect();
    out.sort_by(|x, y| y.delta().cmp(&x.delta()).then_with(|| x.id.cmp(&y.id)));
    Some((from, out))
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` day, or `None` when it is not one.
#[must_use]
pub fn day_number(day: &str) -> Option<i64> {
    let b = day.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let y: i64 = day.get(0..4)?.parse().ok()?;
    let m: u32 = day.get(5..7)?.parse().ok()?;
    let d: u32 = day.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    Some(days_from_civil(y, m, d))
}

/// The `YYYY-MM-DD` of a day number.
#[must_use]
pub fn day_string(n: i64) -> String {
    let (y, m, d) = civil(n);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Year, month (1–12), and day of a day number.
#[must_use]
pub fn civil(n: i64) -> (i64, u32, u32) {
    // Howard Hinnant's civil_from_days (public domain).
    let shifted = n + 719_468;
    let era = shifted.div_euclid(146_097);
    let doe = shifted.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    // Both are small and positive by construction.
    (
        year,
        u32::try_from(month).unwrap_or(1),
        u32::try_from(day).unwrap_or(1),
    )
}

/// Day of the week of a day number, 0 = Monday.
#[must_use]
pub fn weekday(n: i64) -> u32 {
    // 1970-01-01 was a Thursday (3).
    u32::try_from((n + 3).rem_euclid(7)).unwrap_or(0)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    // Howard Hinnant's days_from_civil (public domain).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(day: &str, at_ms: u64, targets: &[(&str, u64)]) -> Point {
        Point {
            day: day.to_owned(),
            at_ms,
            disk_total: Some(1000),
            disk_free: Some(100),
            targets: targets.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
        }
    }

    #[test]
    fn days_round_trip_through_numbers() {
        assert_eq!(day_number("1970-01-01"), Some(0));
        assert_eq!(day_number("2026-12-04"), Some(20_791));
        for n in [-1, 0, 59, 60, 11_016, 20_791, 20_820, 40_000] {
            assert_eq!(day_number(&day_string(n)), Some(n));
        }
        assert_eq!(
            day_number("2024-02-29").map(day_string).as_deref(),
            Some("2024-02-29")
        );
        assert_eq!(day_number("2026-02-29"), None);
        assert_eq!(day_number("2026-13-01"), None);
        assert_eq!(day_number("2026-1-01"), None);
        assert_eq!(day_number("today"), None);
        assert_eq!(weekday(0), 3, "a Thursday");
        assert_eq!(weekday(day_number("2026-12-04").unwrap()), 4, "a Friday");
    }

    #[test]
    fn a_day_keeps_its_latest_measurement_and_old_days_go() {
        let dir = tempfile::tempdir().unwrap();
        let history = History::new(&dir.path().join("reclaim"));
        assert!(history.load().is_empty(), "no file, no history");

        assert!(history
            .record(point("2026-12-03", 1, &[("npm", 10)]))
            .unwrap());
        assert!(history
            .record(point("2026-12-04", 2, &[("npm", 20)]))
            .unwrap());
        assert!(
            !history
                .record(point("2026-12-04", 2, &[("npm", 20)]))
                .unwrap(),
            "the same measurement is not written again"
        );
        assert!(history
            .record(point("2026-12-04", 3, &[("npm", 5)]))
            .unwrap());
        let points = history.load();
        assert_eq!(points.len(), 2);
        assert_eq!(
            points[1].targets["npm"], 5,
            "the later scan of the day wins"
        );

        // 400 days on, the first day is dropped.
        let later = day_string(day_number("2026-12-03").unwrap() + KEEP_DAYS);
        history.record(point(&later, 4, &[])).unwrap();
        let days: Vec<String> = history.load().into_iter().map(|p| p.day).collect();
        assert_eq!(days, ["2026-12-04".to_owned(), later]);

        // A line that does not parse is skipped, not fatal.
        let mut text = fs::read_to_string(history.path()).unwrap();
        text.push_str("{not json\n");
        fs::write(history.path(), text).unwrap();
        assert_eq!(history.load().len(), 2);
        assert!(history.record(point("yesterday", 5, &[])).is_err());
    }

    #[test]
    fn a_point_dated_after_a_later_one_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let history = History::new(&dir.path().join("reclaim"));
        history
            .record(point("2026-12-05", 2, &[("npm", 2)]))
            .unwrap();
        // The time zone moved west: the next point is dated a day earlier.
        history
            .record(point("2026-12-04", 3, &[("npm", 3)]))
            .unwrap();
        let days: Vec<String> = history.load().into_iter().map(|p| p.day).collect();
        assert_eq!(days, ["2026-12-04", "2026-12-05"]);
        // Re-recording the earlier day still keeps one point per day.
        history
            .record(point("2026-12-04", 4, &[("npm", 4)]))
            .unwrap();
        assert_eq!(history.load().len(), 2);
    }

    #[test]
    fn buckets_cover_days_weeks_and_months_ending_today() {
        let today = day_number("2026-12-04").unwrap();
        let points = vec![
            point("2026-11-20", 1, &[("npm", 1)]),
            point("2026-12-01", 2, &[("npm", 2)]),
            point("2026-12-02", 3, &[("npm", 3)]),
        ];

        let month = buckets(&points, Span::Month, today);
        assert_eq!(month.len(), 30);
        assert_eq!(month[29].first, today);
        assert_eq!(month[29].point, None, "nothing measured today");
        assert_eq!(month[27].point, Some(2));
        assert_eq!(day_string(month[0].first), "2026-11-05");

        let quarter = buckets(&points, Span::Quarter, today);
        assert_eq!(quarter.len(), 13);
        assert_eq!((quarter[12].first, quarter[12].last), (today - 6, today));
        assert_eq!(quarter[12].point, Some(2), "the newest point of the week");
        assert_eq!(quarter[10].point, Some(0));

        let year = buckets(&points, Span::Year, today);
        assert_eq!(year.len(), 12);
        assert_eq!(day_string(year[0].first), "2026-01-01");
        assert_eq!(year[11].last, today, "this month ends today");
        assert_eq!(day_string(year[10].last), "2026-11-30");
        assert_eq!(year[10].point, Some(0));
        assert_eq!(year[11].point, Some(2));
        assert_eq!(day_string(Span::Year.first_day(today)), "2026-01-01");
        let january = day_number("2026-01-15").unwrap();
        assert_eq!(day_string(Span::Year.first_day(january)), "2025-02-01");
    }

    #[test]
    fn changes_compare_the_first_point_in_range_with_the_newest() {
        let points = vec![
            point("2026-10-01", 1, &[("npm", 100), ("gradle", 50)]),
            point("2026-11-10", 2, &[("npm", 200), ("gradle", 50), ("go", 5)]),
            point("2026-12-04", 3, &[("npm", 400), ("go", 70)]),
        ];
        let since = day_number("2026-11-04").unwrap();
        let (from, list) = changes(&points, since).unwrap();
        assert_eq!(from, 1);
        let ids: Vec<(&str, i128)> = list.iter().map(|c| (c.id.as_str(), c.delta())).collect();
        assert_eq!(ids, [("npm", 200), ("go", 65), ("gradle", -50)]);

        assert!(changes(&points, day_number("2026-12-01").unwrap()).is_none());
        assert!(changes(&[], 0).is_none());
    }

    #[test]
    fn record_refuses_to_overwrite_on_read_error_and_survives_invalid_utf8_lines() {
        let dir = tempfile::tempdir().unwrap();
        // When history.jsonl is a directory, reading fails with a non-NotFound I/O error.
        let bad_dir = dir.path().join("as-dir");
        let bad_history = History::new(&bad_dir);
        fs::create_dir_all(bad_history.path()).unwrap();
        assert!(bad_history
            .record(point("2026-12-04", 1, &[("npm", 10)]))
            .is_err());
        assert!(bad_history.path().is_dir());

        // A single line with invalid UTF-8 bytes must not wipe valid lines.
        let good_dir = dir.path().join("utf8");
        let history = History::new(&good_dir);
        history
            .record(point("2026-12-03", 1, &[("npm", 10)]))
            .unwrap();
        let mut raw = fs::read(history.path()).unwrap();
        raw.extend_from_slice(b"{\"day\":\"\xff\xfe\"}\n");
        fs::write(history.path(), raw).unwrap();

        history
            .record(point("2026-12-04", 2, &[("npm", 20)]))
            .unwrap();
        let days: Vec<String> = history.load().into_iter().map(|p| p.day).collect();
        assert_eq!(days, ["2026-12-03", "2026-12-04"]);
    }
}
