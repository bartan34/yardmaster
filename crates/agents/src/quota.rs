//! Plan limits as they stand now, cheaply, and when to say something.
//!
//! Codex writes its `rate_limits` (the 5-hour and weekly windows, with `used_percent`
//! and `resets_at`) into every `token_count` event of the rollout it is working on.
//! [`codex_limits`] compares the reading times from recently written rollouts.
//! Only their tails are read, including sessions resumed from older day folders.
//! [`Announced`] turns each reading into the notices worth showing:
//! a window crossing 80 % or 90 %, once per window until it resets.
//!
//! Claude Code keeps no limits on disk: it hands them only to the user's statusLine
//! command. [`relay_claude`] is what that command pipes its input to; it keeps the
//! numbers under Yardmaster's data directory, where [`claude_limits`] reads them
//! (the active sources in [`crate::claude_limits`] write the same file). Cursor keeps
//! none either; when the user turns it on, [`crate::cursor_limits`] asks cursor.com and
//! stores the reading beside Claude's, and so does [`crate::gemini_limits`] for the
//! Gemini app. OpenCode and Copilot keep none anywhere local.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::fsutil::{files_with_ext, modified_ms, subdirs};
use yardmaster_core::Agent;

use crate::model::{LimitSource, RateLimits, RateWindow};
use crate::usage::{rfc3339_ms, window_label};

/// Try a small tail first. A large tool result can push the reading further back.
const TAIL_BYTES: u64 = 64 * 1024;
const MAX_TAIL_BYTES: u64 = 1024 * 1024;
/// Bound the work per poll even when many parallel sessions have no reading.
const CANDIDATES: usize = 16;
/// Search older folders periodically to pick up sessions resumed there.
const HISTORY_INTERVAL: Duration = Duration::from_secs(300);
const RECENT_DAYS: usize = 2;
/// The thresholds a window is announced at, in percent, lowest first.
pub const THRESHOLDS: [u8; 2] = [80, 90];

/// Codex's latest plan reading across recently written rollouts. A tool result
/// can touch a file after another session has recorded a newer limit.
#[must_use]
pub fn codex_limits(root: &Path) -> Option<RateLimits> {
    newest_reading(&newest_rollouts(root))
}

/// The app's recurring limit reader. Most polls only stat files in the newest
/// day folders and the candidates from the last history scan.
#[derive(Debug)]
pub struct LimitPoller {
    codex_root: Option<PathBuf>,
    history_scanned_at: Option<Instant>,
    recent_rollouts: Vec<PathBuf>,
}

impl LimitPoller {
    /// Poll Codex under this root alongside the other tools' stored limits.
    #[must_use]
    pub fn new(codex_root: Option<PathBuf>) -> Self {
        Self {
            codex_root,
            history_scanned_at: None,
            recent_rollouts: Vec::new(),
        }
    }

    /// Re-read the limit snapshots. An explicit refresh also searches older folders.
    pub fn read(&mut self, data_dir: Option<&Path>, force_history: bool) -> Vec<AgentLimits> {
        let codex = self.read_codex(force_history);
        limits_with_codex(codex, data_dir)
    }

    fn read_codex(&mut self, force_history: bool) -> Option<RateLimits> {
        let root = self.codex_root.as_deref()?;
        if force_history
            || self
                .history_scanned_at
                .is_none_or(|at| at.elapsed() >= HISTORY_INTERVAL)
        {
            self.history_scanned_at = Some(Instant::now());
            self.recent_rollouts = newest_rollouts(root);
        } else {
            let mut paths = self.recent_rollouts.clone();
            paths.extend(
                rollout_days(root)
                    .take(RECENT_DAYS)
                    .flat_map(|dir| rollouts_in(&dir)),
            );
            paths.sort_unstable();
            paths.dedup();
            self.recent_rollouts = most_recent_rollouts(paths);
        }
        newest_reading(&self.recent_rollouts)
    }
}

fn newest_reading(paths: &[PathBuf]) -> Option<RateLimits> {
    paths
        .iter()
        .filter_map(|path| rollout_limits(path))
        .max_by_key(|limits| limits.at_ms)
}

fn rollout_limits(path: &Path) -> Option<RateLimits> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut tail = Vec::new();
    for size in [TAIL_BYTES, MAX_TAIL_BYTES] {
        file.seek(SeekFrom::Start(len.saturating_sub(size))).ok()?;
        tail.clear();
        (&mut file).take(size).read_to_end(&mut tail).ok()?;
        let reading = limits_from_tail(&tail);
        if reading.is_some() || len <= size {
            return reading;
        }
    }
    None
}

/// A resumed rollout stays under the date it started, even months later.
fn newest_rollouts(root: &Path) -> Vec<PathBuf> {
    most_recent_rollouts(
        rollout_days(root)
            .chain(std::iter::once(root.join("archived_sessions")))
            .flat_map(|dir| rollouts_in(&dir)),
    )
}

fn rollout_days(root: &Path) -> impl Iterator<Item = PathBuf> {
    subdirs(&root.join("sessions"))
        .unwrap_or_default()
        .into_iter()
        .rev()
        .flat_map(|year| subdirs(&year).unwrap_or_default().into_iter().rev())
        .flat_map(|month| subdirs(&month).unwrap_or_default().into_iter().rev())
}

fn rollouts_in(dir: &Path) -> Vec<PathBuf> {
    let mut paths = files_with_ext(dir, "jsonl").unwrap_or_default();
    paths.retain(|path| crate::codex::is_rollout(path));
    paths
}

fn most_recent_rollouts(paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut found: Vec<(u64, PathBuf)> = paths
        .into_iter()
        .filter_map(|file| Some((modified_ms(&file)?, file)))
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    found.into_iter().take(CANDIDATES).map(|(_, p)| p).collect()
}

/// The last `token_count` event with `rate_limits` in a rollout tail.
#[must_use]
pub fn limits_from_tail(tail: &[u8]) -> Option<RateLimits> {
    #[derive(Deserialize)]
    struct Line<'a> {
        timestamp: Option<String>,
        #[serde(rename = "type")]
        kind: Option<String>,
        #[serde(borrow)]
        payload: Option<Payload<'a>>,
    }
    #[derive(Deserialize)]
    struct Payload<'a> {
        #[serde(rename = "type")]
        kind: Option<String>,
        #[serde(borrow)]
        rate_limits: Option<&'a RawValue>,
    }
    for raw in tail.split(|b| *b == b'\n').rev() {
        let Ok(line) = serde_json::from_slice::<Line>(raw.trim_ascii()) else {
            continue; // the first piece of the tail is usually a partial line
        };
        if line.kind.as_deref() != Some("event_msg") {
            continue;
        }
        let Some(payload) = line.payload else {
            continue;
        };
        if payload.kind.as_deref() != Some("token_count") {
            continue;
        }
        let Some(limits) = payload.rate_limits else {
            continue;
        };
        let at_ms = line.timestamp.as_deref().and_then(rfc3339_ms).unwrap_or(0);
        if let Some(parsed) = crate::codex::parse_rate_limits(limits.get(), at_ms) {
            return Some(parsed);
        }
    }
    None
}

/// The most a relay reads from stdin. Claude Code's statusLine JSON is a few KiB; a
/// larger input is not that JSON and is ignored.
pub const RELAY_MAX_BYTES: u64 = 1024 * 1024;
/// The most a stored reading may weigh when read back.
const STORED_MAX_BYTES: u64 = 64 * 1024;

/// One tool's plan limits as last seen on this machine.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentLimits {
    /// Whose limits these are.
    pub agent: Agent,
    /// The reading.
    pub limits: RateLimits,
}

/// Where the relay keeps Claude Code's last reading: `limits/claude.json` under
/// Yardmaster's data directory.
#[must_use]
pub fn claude_limits_path(data_dir: &Path) -> PathBuf {
    data_dir.join("limits").join("claude.json")
}

/// Keep Claude Code's plan limits from the JSON its statusLine command receives on
/// stdin, so Yardmaster can show them later. Claude Code writes them nowhere on disk;
/// it hands them only to that command (`rate_limits.five_hour` and `.seven_day`, each
/// `used_percentage` and `resets_at` in Unix seconds, on Pro and Max plans after the
/// first reply). The user adds the relay to their own statusLine script; Yardmaster
/// never edits Claude Code's settings.
///
/// Only the window numbers and the time are kept: nothing else in the input (paths,
/// session ids, model, cost) is parsed, stored, or logged. Reads at most
/// [`RELAY_MAX_BYTES`]. An input without rate limits (before the first reply, or on an
/// API-key plan) leaves the stored reading as it is. The write is atomic (a temp file
/// in the same folder, then a rename), so concurrent sessions never leave a torn file.
///
/// Returns the reading stored, or `None` when the input held no limits.
///
/// # Errors
///
/// [`Error::Io`] when stdin cannot be read or the reading cannot be written.
pub fn relay_claude(
    input: impl Read,
    data_dir: &Path,
    now_ms: u64,
) -> crate::Result<Option<RateLimits>> {
    let mut buf = Vec::new();
    input
        .take(RELAY_MAX_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|source| crate::Error::Io {
            path: PathBuf::from("<stdin>"),
            source,
        })?;
    if buf.len() as u64 > RELAY_MAX_BYTES {
        return Ok(None);
    }
    let Some(mut limits) = claude_limits_from_status(&buf, now_ms) else {
        return Ok(None);
    };
    // The status line carries the 5-hour and weekly windows only. What an active
    // source read besides (a model's own weekly limit, the free resets, the plan) is
    // kept until that source reads again, so the relay does not wipe it.
    if let Some(previous) = claude_limits(data_dir) {
        limits
            .windows
            .extend(previous.windows.into_iter().filter(|w| w.scope.is_some()));
        limits.resets = previous.resets;
        limits.plan = previous.plan;
    }
    let path = claude_limits_path(data_dir);
    write_limits(&path, &limits).map_err(|source| crate::Error::Io { path, source })?;
    Ok(Some(limits))
}

/// Claude Code's last reading under `data_dir` (from the relay or an active source,
/// see [`crate::claude_limits`]), checked again on the way in (finite percentages
/// clamped to 0–100, known window lengths and scopes only, a short plan name). `None` when no
/// reading has arrived or the file is not one the relay wrote.
#[must_use]
pub fn claude_limits(data_dir: &Path) -> Option<RateLimits> {
    let file = File::open(claude_limits_path(data_dir)).ok()?;
    let mut buf = Vec::new();
    file.take(STORED_MAX_BYTES + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > STORED_MAX_BYTES {
        return None;
    }
    let stored: RateLimits = serde_json::from_slice(&buf).ok()?;
    let windows: Vec<RateWindow> = stored
        .windows
        .into_iter()
        .filter(|w| {
            w.used_percent.is_finite() && matches!(w.window_minutes, Some(FIVE_HOURS | WEEK))
        })
        // A scope is a model name the sources wrote (`Sonnet`, `Fable`); anything
        // else drops the window rather than showing an unchecked label.
        .filter(|w| {
            w.scope
                .as_deref()
                .is_none_or(crate::claude_limits::scope_ok)
        })
        .map(|w| RateWindow {
            used_percent: w.used_percent.clamp(0.0, 100.0),
            ..w
        })
        .collect();
    let resets = stored
        .resets
        .filter(|r| r.available > 0 && r.expiring <= r.available);
    // Only the plan names Yardmaster itself writes.
    let plan = stored.plan.filter(|p| {
        matches!(
            p.as_str(),
            "Free" | "Pro" | "Max" | "Max 5x" | "Max 20x" | "Team" | "Enterprise"
        )
    });
    (!windows.is_empty()).then_some(RateLimits {
        at_ms: stored.at_ms,
        plan,
        windows,
        // A reading from before sources were recorded came from the relay.
        source: Some(stored.source.unwrap_or(LimitSource::Relay)),
        resets,
    })
}

/// Every tool's plan limits that this machine keeps: Claude Code's last reading
/// under `data_dir` (relay or active source), Codex from recent rollouts under
/// `codex_root` with the reset credits last read under `data_dir`, and Cursor's and
/// Gemini's last readings under `data_dir` (see [`crate::cursor_limits`] and
/// [`crate::gemini_limits`]; Gemini's under [`Agent::GeminiCli`]). Other tools keep no
/// limits and are absent.
#[must_use]
pub fn all_limits(codex_root: Option<&Path>, data_dir: Option<&Path>) -> Vec<AgentLimits> {
    limits_with_codex(codex_root.and_then(codex_limits), data_dir)
}

fn limits_with_codex(codex: Option<RateLimits>, data_dir: Option<&Path>) -> Vec<AgentLimits> {
    let now_ms = crate::live::now_ms();
    let claude = data_dir.and_then(claude_limits).map(|limits| AgentLimits {
        agent: Agent::ClaudeCode,
        limits,
    });
    let codex = codex.map(|mut limits| {
        limits.resets = data_dir.and_then(|d| crate::codex_resets::codex_resets(d, now_ms));
        AgentLimits {
            agent: Agent::Codex,
            limits,
        }
    });
    let cursor = data_dir
        .and_then(crate::cursor_limits::cursor_limits)
        .map(|limits| AgentLimits {
            agent: Agent::Cursor,
            limits,
        });
    // One "Gemini" entry for the Gemini app's agent and chat quota (keyed on Gemini
    // CLI, the agent id the clients draw Gemini's icon for).
    let gemini = data_dir
        .and_then(crate::gemini_limits::gemini_limits)
        .map(|limits| AgentLimits {
            agent: Agent::GeminiCli,
            limits,
        });
    claude
        .into_iter()
        .chain(codex)
        .chain(cursor)
        .chain(gemini)
        .collect()
}

const FIVE_HOURS: u64 = 300;
const WEEK: u64 = 7 * 24 * 60;

/// The limits in a statusLine input, or `None` when it carries none.
fn claude_limits_from_status(input: &[u8], now_ms: u64) -> Option<RateLimits> {
    #[derive(Deserialize)]
    struct Status {
        rate_limits: Option<Windows>,
    }
    #[derive(Deserialize)]
    struct Windows {
        five_hour: Option<Window>,
        seven_day: Option<Window>,
    }
    #[derive(Deserialize)]
    struct Window {
        used_percentage: Option<f64>,
        resets_at: Option<f64>,
    }
    let status: Status = serde_json::from_slice(input).ok()?;
    let windows = status.rate_limits?;
    let windows: Vec<RateWindow> = [(FIVE_HOURS, windows.five_hour), (WEEK, windows.seven_day)]
        .into_iter()
        .filter_map(|(minutes, w)| {
            let w = w?;
            let used = w.used_percentage.filter(|p| p.is_finite())?;
            Some(RateWindow {
                used_percent: used.clamp(0.0, 100.0),
                window_minutes: Some(minutes),
                resets_at_ms: w.resets_at.and_then(seconds_to_ms),
                scope: None,
            })
        })
        .collect();
    (!windows.is_empty()).then_some(RateLimits {
        at_ms: now_ms,
        plan: None,
        windows,
        source: Some(LimitSource::Relay),
        resets: None,
    })
}

/// Unix seconds (possibly fractional) to milliseconds; `None` when not a plausible
/// time (negative, not finite, or past the year 9999).
fn seconds_to_ms(seconds: f64) -> Option<u64> {
    const MAX_SECONDS: f64 = 253_402_300_799.0;
    if !seconds.is_finite() || !(0.0..=MAX_SECONDS).contains(&seconds) {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // range checked above
    Some((seconds * 1000.0).round() as u64)
}

/// Store a reading atomically (a temp file in the same folder, then a rename).
pub(crate) fn write_limits(path: &Path, limits: &RateLimits) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("no parent directory"))?;
    std::fs::create_dir_all(dir)?;
    let json = serde_json::to_vec(limits).map_err(std::io::Error::other)?;
    // One temp file per process and target: several Claude Code sessions may relay at
    // once, and other tools' readings share the folder.
    let name = path
        .file_name()
        .map_or_else(|| "limits".into(), |n| n.to_string_lossy());
    let tmp = crate::fsutil::unique_temp_path(dir, &name);
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// `5h 13% · 7d 12%`, for a statusLine or a menu: each window's use at `now_ms`
/// (0 % once it has reset).
#[must_use]
pub fn short_line(limits: &RateLimits, now_ms: u64) -> String {
    const DAY: u64 = 24 * 60;
    limits
        .windows
        .iter()
        .map(|w| {
            let label = match w.window_minutes {
                Some(m) if m > 0 && m % DAY == 0 => format!("{}d", m / DAY),
                Some(m) if m > 0 && m % 60 == 0 => format!("{}h", m / 60),
                Some(m) => format!("{m}m"),
                None => "limit".to_owned(),
            };
            format!("{label} {:.0}%", w.used_at(now_ms))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// A plan-limit window that just crossed a threshold.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuotaAlert {
    /// `5-hour`, `weekly`.
    pub window: String,
    /// The threshold crossed, in percent.
    pub threshold: u8,
    /// The window's use now, in percent.
    pub used_percent: f64,
    /// When the window resets, milliseconds since the Unix epoch, when known.
    pub resets_at_ms: Option<u64>,
    /// `Codex 5-hour limit at 82 %`, `Claude Code weekly limit at 95 %`.
    pub title: String,
    /// `Resets at 17:30` or `Window resets later`.
    pub body: String,
}

/// A window that was announced is armed again when its reset moved later by more than
/// this (a new window), not for the jitter between sources.
const NEW_WINDOW_MS: u64 = 60 * 60 * 1000;
/// A window that fell below this percentage has surely been reset.
const REARM_BELOW: f64 = 50.0;
/// An entry not seen for this long is dropped from the record.
const FORGET_MS: u64 = 8 * 24 * 60 * 60 * 1000;

/// What was announced for one window, keyed by tool, window length, and scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    agent: String,
    window_minutes: Option<u64>,
    scope: Option<String>,
    /// The highest threshold announced (or silently recorded) for this window.
    threshold: u8,
    resets_at_ms: Option<u64>,
    last_ms: u64,
}

impl Seen {
    fn is(&self, agent: &str, window: &RateWindow) -> bool {
        self.agent == agent
            && self.window_minutes == window.window_minutes
            && self.scope == window.scope
    }
}

/// The record of which limit thresholds were already announced, per (tool, window
/// length, scope), kept in `limits/announced.json` under the data directory so a
/// restart does not announce again. A threshold is announced once per window; the
/// window is armed again only when it has reset (its reset time passed, moved later
/// by more than an hour, or its use fell under 50 %). Jitter in `resets_at_ms`
/// between readings or sources, other windows of the same length, and a percentage
/// wobbling around a threshold never announce twice. Holds labels, thresholds, and
/// times only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Announced {
    seen: Vec<Seen>,
}

/// Where the record lives under `data_dir`.
#[must_use]
pub fn announced_path(data_dir: &Path) -> PathBuf {
    data_dir.join("limits").join("announced.json")
}

impl Announced {
    /// The stored record, or an empty one when missing or unreadable.
    #[must_use]
    pub fn load(data_dir: &Path) -> Self {
        let Ok(file) = File::open(announced_path(data_dir)) else {
            return Self::default();
        };
        let mut buf = Vec::new();
        if file
            .take(STORED_MAX_BYTES + 1)
            .read_to_end(&mut buf)
            .is_err()
            || buf.len() as u64 > STORED_MAX_BYTES
        {
            return Self::default();
        }
        serde_json::from_slice(&buf).unwrap_or_default()
    }

    /// Store the record atomically.
    ///
    /// # Errors
    ///
    /// The I/O error when it cannot be written.
    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        let path = announced_path(data_dir);
        let dir = path
            .parent()
            .ok_or_else(|| std::io::Error::other("no parent directory"))?;
        std::fs::create_dir_all(dir)?;
        let json = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        let tmp = crate::fsutil::unique_temp_path(dir, "announced.json");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, &path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// Whether anything is recorded for `agent`.
    #[must_use]
    pub fn knows(&self, agent: &str) -> bool {
        self.seen.iter().any(|s| s.agent == agent)
    }

    /// The alerts a reading deserves at `now_ms`, updating the record. A window is
    /// announced at the highest threshold it is at or above that was not announced
    /// yet for this window. With `announce` false (notifications off) the record is
    /// updated and nothing is returned. A window with no entry yet is recorded without
    /// an alert when `quiet_new` is set: the first reading after launch is old news
    /// (like the first port scan), but a window already known from an earlier run
    /// still announces what it newly crosses. `agent` names the tool in the title.
    pub fn update(
        &mut self,
        agent: &str,
        limits: &RateLimits,
        now_ms: u64,
        announce: bool,
        quiet_new: bool,
    ) -> Vec<QuotaAlert> {
        let mut out = Vec::new();
        for window in &limits.windows {
            let used = window.used_at(now_ms);
            let mut pos = self.seen.iter().position(|s| s.is(agent, window));
            if let Some(i) = pos {
                let e = &self.seen[i];
                let later = matches!((e.resets_at_ms, window.resets_at_ms),
                    (Some(old), Some(new)) if new > old.saturating_add(NEW_WINDOW_MS));
                let passed = matches!((e.resets_at_ms, window.resets_at_ms),
                    (Some(old), Some(new)) if old <= now_ms && new > now_ms);
                if later || passed || used < REARM_BELOW {
                    self.seen.remove(i);
                    pos = None;
                }
            }
            let announced = pos.map_or(0, |i| self.seen[i].threshold);
            let crossed = THRESHOLDS
                .iter()
                .rev()
                .find(|t| used >= f64::from(**t) && **t > announced)
                .copied();
            let Some(threshold) = crossed else {
                if let Some(i) = pos {
                    let e = &mut self.seen[i];
                    e.last_ms = now_ms;
                    e.resets_at_ms = e.resets_at_ms.or(window.resets_at_ms);
                }
                continue;
            };
            let entry = Seen {
                agent: agent.to_owned(),
                window_minutes: window.window_minutes,
                scope: window.scope.clone(),
                threshold,
                resets_at_ms: pos
                    .and_then(|i| self.seen[i].resets_at_ms)
                    .or(window.resets_at_ms),
                last_ms: now_ms,
            };
            match pos {
                Some(i) => self.seen[i] = entry,
                None => self.seen.push(entry),
            }
            if !announce || (quiet_new && pos.is_none()) {
                continue;
            }
            let mut label = window_label(window.window_minutes);
            if let Some(scope) = &window.scope {
                label = format!("{scope} {label}");
            }
            out.push(QuotaAlert {
                window: label.clone(),
                threshold,
                used_percent: window.used_percent,
                resets_at_ms: window.resets_at_ms,
                title: format!("{agent} {label} limit at {} %", used.round()),
                body: match window.resets_at_ms {
                    Some(at) => format!("Resets {}", crate::usage::local_format(at, "%a %H:%M")),
                    None => "The window resets later".to_owned(),
                },
            });
        }
        self.seen
            .retain(|s| now_ms.saturating_sub(s.last_ms) < FORGET_MS);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(at_ms: u64, five: f64, five_reset: Option<u64>, week: f64) -> RateLimits {
        RateLimits {
            at_ms,
            plan: Some("plus".into()),
            windows: vec![
                RateWindow {
                    used_percent: five,
                    window_minutes: Some(300),
                    resets_at_ms: five_reset,
                    scope: None,
                },
                RateWindow {
                    used_percent: week,
                    window_minutes: Some(10080),
                    resets_at_ms: Some(2_000_000),
                    scope: None,
                },
            ],
            resets: None,
            source: None,
        }
    }

    fn win(used: f64, resets: Option<u64>, scope: Option<&str>) -> RateWindow {
        RateWindow {
            used_percent: used,
            window_minutes: Some(WEEK),
            resets_at_ms: resets,
            scope: scope.map(str::to_owned),
        }
    }

    fn one(windows: Vec<RateWindow>) -> RateLimits {
        RateLimits {
            at_ms: 0,
            plan: None,
            windows,
            resets: None,
            source: None,
        }
    }

    const DAY_MS: u64 = 24 * 3_600_000;

    fn count(rec: &mut Announced, used: f64, resets: Option<u64>, now: u64) -> Vec<QuotaAlert> {
        rec.update(
            "Codex",
            &one(vec![win(used, resets, None)]),
            now,
            true,
            false,
        )
    }

    #[test]
    fn announces_80_then_90_once_each() {
        let mut rec = Announced::default();
        let r = Some(10 * DAY_MS);
        let now = DAY_MS;
        let found = count(&mut rec, 50.0, r, now);
        assert!(found.is_empty(), "{found:?}");
        let got = count(&mut rec, 83.0, r, now);
        assert_eq!((got.len(), got[0].threshold), (1, 80));
        assert_eq!(got[0].title, "Codex weekly limit at 83 %");
        // Wobbling around 80 and 90: nothing.
        for used in [79.0, 85.0, 81.0, 89.9, 80.0] {
            let got = count(&mut rec, used, r, now);
            assert!(got.is_empty(), "{used}: {got:?}");
        }
        let got = count(&mut rec, 91.0, r, now);
        assert_eq!((got.len(), got[0].threshold), (1, 90));
        for used in [89.0, 95.0, 100.0, 91.0] {
            let found = count(&mut rec, used, r, now);
            assert!(found.is_empty(), "{found:?}");
        }
        // Jumping over both reports the higher one only.
        let got = count(&mut Announced::default(), 97.0, r, now);
        assert_eq!((got.len(), got[0].threshold), (1, 90));
    }

    #[test]
    fn jittering_resets_do_not_announce_again() {
        let mut rec = Announced::default();
        let base = 10 * DAY_MS;
        let now = DAY_MS;
        assert_eq!(count(&mut rec, 85.0, Some(base), now).len(), 1);
        // Seconds and minutes of difference between sources, or none at all.
        for jitter in [1_000, 59_000, 400_000, 1_800_000, 0] {
            let got = count(&mut rec, 86.0, Some(base + jitter), now + jitter);
            assert!(got.is_empty(), "{jitter}: {got:?}");
        }
        let found = count(&mut rec, 86.0, None, now);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn same_length_windows_with_other_scopes_are_separate() {
        let mut rec = Announced::default();
        let r = Some(10 * DAY_MS);
        let now = DAY_MS;
        let a = one(vec![win(85.0, r, None), win(20.0, r, Some("Fable"))]);
        assert_eq!(rec.update("Claude Code", &a, now, true, false).len(), 1);
        let b = one(vec![win(85.0, r, None), win(92.0, r, Some("Fable"))]);
        let got = rec.update("Claude Code", &b, now, true, false);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].threshold, 90);
        assert_eq!(got[0].title, "Claude Code Fable weekly limit at 92 %");
        let found = rec.update("Claude Code", &b, now, true, false);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn a_reset_arms_the_window_again() {
        let mut rec = Announced::default();
        let now = DAY_MS;
        assert_eq!(count(&mut rec, 92.0, Some(now + 1_000), now).len(), 1);
        // The reset moved a week later: a new window.
        let next = Some(now + 7 * DAY_MS);
        assert_eq!(count(&mut rec, 85.0, next, now + 2_000).len(), 1);
        // Use fell well under: reset even with the same reset time.
        let found = count(&mut rec, 10.0, next, now + 3_000);
        assert!(found.is_empty(), "{found:?}");
        assert_eq!(count(&mut rec, 82.0, next, now + 4_000).len(), 1);
        // A stale reading past its reset time announces nothing.
        let found = count(&mut Announced::default(), 95.0, Some(now - 1), now);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn a_restart_with_the_record_does_not_announce_again() {
        let dir = temp_dir("announced");
        let r = Some(10 * DAY_MS);
        let now = DAY_MS;
        let mut rec = Announced::load(&dir);
        assert!(!rec.knows("Codex"));
        assert_eq!(count(&mut rec, 85.0, r, now).len(), 1);
        rec.save(&dir).unwrap();
        let mut again = Announced::load(&dir);
        assert!(again.knows("Codex"));
        let quiet = |rec: &mut Announced, used, now| {
            rec.update("Codex", &one(vec![win(used, r, None)]), now, true, true)
        };
        let found = quiet(&mut again, 86.0, now + 5);
        assert!(found.is_empty(), "{found:?}");
        // What it newly crosses since is still announced.
        assert_eq!(quiet(&mut again, 91.0, now + 9).len(), 1);
        let names: Vec<_> = std::fs::read_dir(dir.join("limits"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("announced.json")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_first_reading_after_launch_is_quiet_and_off_means_silent() {
        let r = Some(10 * DAY_MS);
        let now = DAY_MS;
        let mut rec = Announced::default();
        let w = one(vec![win(85.0, r, None)]);
        let found = rec.update("Codex", &w, now, true, true);
        assert!(found.is_empty(), "{found:?}");
        let found = count(&mut rec, 86.0, r, now);
        assert!(found.is_empty(), "{found:?}");
        let mut off = Announced::default();
        let found = off.update("Codex", &w, now, false, false);
        assert!(found.is_empty(), "{found:?}");
        let found = count(&mut off, 86.0, r, now);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn reads_the_last_token_count_in_a_tail() {
        let tail = br#"{"timestamp":"2026-10-10T10:00:00.000Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":40.0,"window_minutes":300,"resets_at":1700000000},"secondary":{"used_percent":12.5,"window_minutes":10080},"plan_type":"plus"}}}
{"timestamp":"2026-10-10T10:05:00.000Z","type":"event_msg","payload":{"type":"agent_message","message":"hi"}}
{"timestamp":"2026-10-10T10:06:00.000Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":44.0,"window_minutes":300,"resets_at":1700000000},"plan_type":"plus"}}}
{"timestamp":"2026-10-10T10:07:00.000Z","type":"response_item","payload":{"type":"message"}}"#;
        let limits = limits_from_tail(tail).unwrap();
        assert_eq!(limits.windows.len(), 1);
        assert!((limits.windows[0].used_percent - 44.0).abs() < f64::EPSILON);
        assert_eq!(limits.plan.as_deref(), Some("plus"));
        assert_eq!(
            limits.at_ms,
            rfc3339_ms("2026-10-10T10:06:00.000Z").unwrap()
        );
        assert!(limits_from_tail(b"{\"type\":\"session_meta\"}\n").is_none());
        assert!(limits_from_tail(b"garbage").is_none());
    }

    #[test]
    fn finds_the_newest_rollout() {
        let dir = std::env::temp_dir().join(format!("yardmaster-quota-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let old = dir.join("sessions/2026/10/08");
        let new = dir.join("sessions/2026/10/10");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join("rollout-a.jsonl"), "x").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(new.join("rollout-b.jsonl"), r#"{"timestamp":"2026-10-10T10:06:00.000Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":81.0,"window_minutes":300}}}}"#).unwrap();
        let archived = dir.join("archived_sessions");
        std::fs::create_dir_all(&archived).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(archived.join("rollout-c.jsonl"), "no limits here").unwrap();
        assert_eq!(
            newest_rollouts(&dir),
            vec![
                archived.join("rollout-c.jsonl"),
                new.join("rollout-b.jsonl"),
                old.join("rollout-a.jsonl")
            ]
        );
        assert!((codex_limits(&dir).unwrap().windows[0].used_percent - 81.0).abs() < f64::EPSILON);
        assert!(codex_limits(Path::new("/nonexistent/yardmaster")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    const EARLY: &str = r#"{"timestamp":"2026-10-10T10:00:00Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":25}}}}"#;
    const LATE: &str = r#"{"timestamp":"2026-10-10T10:20:00Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":45}}}}"#;

    #[test]
    fn codex_limits_survive_long_tool_output() {
        let dir = temp_dir("quota-output");
        let day = dir.join("sessions/2026/10/10");
        std::fs::create_dir_all(&day).unwrap();
        let output = "x".repeat(70_000);
        std::fs::write(
            day.join("rollout-a.jsonl"),
            format!(
                "{LATE}\n{{\"type\":\"response_item\",\"payload\":{{\"output\":\"{output}\"}}}}\n"
            ),
        )
        .unwrap();
        assert_eq!(codex_limits(&dir), limits_from_tail(LATE.as_bytes()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn codex_limits_use_event_time_across_parallel_rollouts() {
        let dir = temp_dir("quota-parallel");
        let day = dir.join("sessions/2026/10/10");
        std::fs::create_dir_all(&day).unwrap();
        let newer = day.join("rollout-b.jsonl");
        std::fs::write(&newer, LATE).unwrap();
        // A newer reading in a file last modified before a sibling's tool output.
        File::options()
            .write(true)
            .open(newer)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000))
            .unwrap();
        std::fs::write(day.join("rollout-a.jsonl"), EARLY).unwrap();
        assert_eq!(codex_limits(&dir), limits_from_tail(LATE.as_bytes()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn codex_limits_include_resumed_sessions_from_older_days() {
        let dir = temp_dir("quota-resumed");
        for (day, line) in [("08", LATE), ("09", EARLY), ("10", EARLY)] {
            let folder = dir.join("sessions/2026/10").join(day);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("rollout-a.jsonl"), line).unwrap();
        }
        assert_eq!(codex_limits(&dir), limits_from_tail(LATE.as_bytes()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn codex_poll_searches_history_periodically_and_on_manual_refresh() {
        let dir = temp_dir("quota-poll");
        for day in ["09", "10"] {
            let folder = dir.join("sessions/2026/10").join(day);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("rollout-a.jsonl"), EARLY).unwrap();
        }
        let mut poll = LimitPoller::new(Some(dir.clone()));
        assert_eq!(poll.read_codex(false), limits_from_tail(EARLY.as_bytes()));
        let older_day = dir.join("sessions/2026/10/08");
        std::fs::create_dir_all(&older_day).unwrap();
        let resumed = older_day.join("rollout-resumed.jsonl");
        std::fs::write(&resumed, LATE).unwrap();
        assert_eq!(poll.read_codex(false), limits_from_tail(EARLY.as_bytes()));
        assert_eq!(poll.read_codex(true), limits_from_tail(LATE.as_bytes()));

        std::fs::remove_file(resumed).unwrap();
        std::fs::write(older_day.join("rollout-other.jsonl"), LATE).unwrap();
        assert_eq!(poll.read_codex(false), limits_from_tail(EARLY.as_bytes()));
        poll.history_scanned_at = Some(Instant::now().checked_sub(HISTORY_INTERVAL).unwrap());
        assert_eq!(poll.read_codex(false), limits_from_tail(LATE.as_bytes()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A statusLine input as Claude Code sends it, trimmed, hand-written.
    const STATUS: &str = r#"{"session_id":"00000000-0000-0000-0000-000000000000","transcript_path":"/tmp/x.jsonl","cwd":"/tmp/project","model":{"id":"claude-opus","display_name":"Opus"},"workspace":{"current_dir":"/tmp/project"},"cost":{"total_cost_usd":1.5},"rate_limits":{"five_hour":{"used_percentage":13.4,"resets_at":1793520000},"seven_day":{"used_percentage":12,"resets_at":1793865600}}}"#;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("yardmaster-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn relays_only_the_limit_numbers() {
        let dir = temp_dir("relay");
        let got = relay_claude(STATUS.as_bytes(), &dir, 42).unwrap().unwrap();
        assert_eq!(got.at_ms, 42);
        assert_eq!(got.windows.len(), 2);
        assert_eq!(got.windows[0].window_minutes, Some(300));
        assert!((got.windows[0].used_percent - 13.4).abs() < f64::EPSILON);
        assert_eq!(got.windows[0].resets_at_ms, Some(1_793_520_000_000));
        assert_eq!(got.windows[1].window_minutes, Some(10080));
        // Nothing but the numbers reaches the disk.
        let stored = std::fs::read_to_string(claude_limits_path(&dir)).unwrap();
        for leak in ["session", "tmp", "project", "Opus", "cost", "1.5"] {
            assert!(!stored.contains(leak), "{leak} in {stored}");
        }
        assert_eq!(claude_limits(&dir), Some(got.clone()));
        // No temp file is left behind.
        let names: Vec<_> = std::fs::read_dir(dir.join("limits"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("claude.json")]);

        // Before the first reply there are no limits: the last reading stays.
        assert!(
            relay_claude(&br#"{"session_id":"x","model":{}}"#[..], &dir, 50)
                .unwrap()
                .is_none()
        );
        assert!(relay_claude(&b"not json"[..], &dir, 50).unwrap().is_none());
        assert_eq!(claude_limits(&dir).map(|l| l.at_ms), Some(42));

        // A window Claude Code dropped after its reset is simply absent.
        let weekly_only = r#"{"rate_limits":{"seven_day":{"used_percentage":140,"resets_at":-5}}}"#;
        let got = relay_claude(weekly_only.as_bytes(), &dir, 60)
            .unwrap()
            .unwrap();
        assert_eq!(got.windows.len(), 1);
        assert!((got.windows[0].used_percent - 100.0).abs() < f64::EPSILON);
        assert_eq!(got.windows[0].resets_at_ms, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_relay_keeps_what_an_active_source_read_besides() {
        let dir = temp_dir("relay-keep");
        let path = claude_limits_path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let oauth = RateLimits {
            at_ms: 10,
            plan: Some("Max".into()),
            windows: vec![
                RateWindow {
                    used_percent: 50.0,
                    window_minutes: Some(WEEK),
                    resets_at_ms: None,
                    scope: None,
                },
                RateWindow {
                    used_percent: 27.0,
                    window_minutes: Some(WEEK),
                    resets_at_ms: None,
                    scope: Some("Fable".into()),
                },
            ],
            source: Some(LimitSource::Oauth),
            resets: crate::ResetCredits::from_expiries(&[Some(99), None]),
        };
        write_limits(&path, &oauth).unwrap();
        let got = relay_claude(STATUS.as_bytes(), &dir, 42).unwrap().unwrap();
        let scopes: Vec<_> = got.windows.iter().map(|w| w.scope.as_deref()).collect();
        assert_eq!(scopes, [None, None, Some("Fable")]);
        assert!((got.windows[1].used_percent - 12.0).abs() < f64::EPSILON);
        assert_eq!(got.plan.as_deref(), Some("Max"));
        assert_eq!(got.resets.as_ref().map(|r| r.available), Some(2));
        assert_eq!(got.source, Some(LimitSource::Relay));
        assert_eq!(claude_limits(&dir), Some(got));
        // A scope that is not a model name is dropped on the way in.
        std::fs::write(&path, r#"{"at_ms":7,"windows":[{"used_percent":5.0,"window_minutes":10080,"resets_at_ms":null,"scope":"<script>"}]}"#).unwrap();
        assert!(claude_limits(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relay_ignores_oversized_input() {
        let dir = temp_dir("relay-big");
        let mut big = STATUS.as_bytes().to_vec();
        big.extend(std::iter::repeat_n(
            b' ',
            usize::try_from(RELAY_MAX_BYTES).unwrap(),
        ));
        assert!(relay_claude(big.as_slice(), &dir, 1).unwrap().is_none());
        assert!(claude_limits(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stored_readings_are_checked_again() {
        let dir = temp_dir("relay-read");
        let path = claude_limits_path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"at_ms":7,"plan":"secret","windows":[{"used_percent":250.0,"window_minutes":300,"resets_at_ms":null},{"used_percent":5.0,"window_minutes":17,"resets_at_ms":null}]}"#).unwrap();
        let got = claude_limits(&dir).unwrap();
        assert_eq!(got.plan, None);
        assert_eq!(got.source, Some(LimitSource::Relay));
        assert_eq!(got.windows.len(), 1);
        assert!((got.windows[0].used_percent - 100.0).abs() < f64::EPSILON);
        std::fs::write(&path, "garbage").unwrap();
        assert!(claude_limits(&dir).is_none());
        assert!(claude_limits(Path::new("/nonexistent/yardmaster")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn short_line_reads_zero_after_a_reset() {
        let mut r = limits(0, 13.4, Some(5_000), 12.0);
        assert_eq!(short_line(&r, 2_000), "5h 13% · 7d 12%");
        assert_eq!(short_line(&r, 6_000), "5h 0% · 7d 12%");
        r.windows[0].window_minutes = Some(43_200);
        assert_eq!(short_line(&r, 0), "30d 13% · 7d 12%");
    }
}
