//! The Hygiene view: credentials that ended up in agent files, and what one session did.
//!
//! Read-only over `yardmaster_agents::hygiene`. The credential value never reaches this
//! module (hits carry only a fingerprint, a key name, and a masked preview); every label
//! the WebView shows is made here.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use yardmaster_agents::hygiene::risks::{self, DEFAULT_DAYS};
use yardmaster_agents::hygiene::{
    Action, Audit, Confidence, Risk, RiskFeed, RiskRow, ScanLog, SecretGroup, SecretHit,
    SecretReport, SessionRisks,
};
use yardmaster_agents::usage::{local_format, rfc3339_ms};
use yardmaster_agents::Session;
use yardmaster_core::redact::strip_control;
use yardmaster_core::{Agent, HygieneScan};

use crate::sessions::{count_label, key as session_key, project_label, size_label, tilde};
use crate::view::human_age;

/// Hits listed per group; the rest is counted in `more`.
const HITS_PER_GROUP: usize = 50;
/// Longest session label.
const LABEL_CHARS: usize = 60;

/// What the Secrets section asks for.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SecretsRequest {
    /// Only this agent's sessions; all agents when absent. Config files are always scanned.
    pub agent: Option<Agent>,
}

/// The result of one scan.
#[derive(Debug, Clone, Serialize)]
pub struct SecretsPayload {
    /// `12 credentials in 291 places`.
    pub summary: String,
    /// `786 MB in 1,297 files · 1.5 s`.
    pub detail: String,
    /// Groups with high confidence (the nav badge).
    pub high: u32,
    /// High confidence first, then the most places first.
    pub groups: Vec<SecretGroupRow>,
    /// Anything the scan could not do.
    pub notes: Vec<String>,
    /// The scan record after this scan.
    pub status: ScanStatus,
}

/// The scan record, for the Secrets header.
#[derive(Debug, Clone, Serialize)]
pub struct ScanStatus {
    /// `Last scheduled scan Wed 3 Dec 10:42 · 2 new since Tue 2 Dec 10:40`; `None`
    /// before any full scan.
    pub last: Option<String>,
    /// `Scheduled: daily · next in about 5 h`, or `Scheduled scans are off`.
    pub schedule: String,
    /// A full scan (scheduled or clicked) runs now.
    pub running: bool,
}

/// One credential wherever it appears.
#[derive(Debug, Clone, Serialize)]
pub struct SecretGroupRow {
    /// Stable React key.
    pub key: String,
    /// The scanner's fingerprint of the value (a hash, never the value).
    pub fingerprint: String,
    /// `known token`, `private key`, …
    pub kind: String,
    /// `GitHub token`, the key name, …
    pub label: String,
    /// The key or variable name when there is one.
    pub key_name: Option<String>,
    /// `high` or `medium`.
    pub confidence: String,
    /// Occurrences.
    pub places: u32,
    /// Distinct sessions.
    pub sessions: u32,
    /// Distinct files.
    pub files: u32,
    /// The first places, capped.
    pub hits: Vec<SecretHitRow>,
    /// Places beyond the cap.
    pub more: u32,
    /// Every chat (`agent:id`) with a hit in this group, listed or not, each once:
    /// what "archive the chats" acts on. Hits outside a session have no key here.
    pub session_keys: Vec<String>,
    /// First seen since the scan before the latest scheduled one (see
    /// `ScanLog::baseline_ms`).
    pub is_new: bool,
}

/// One occurrence of a credential.
#[derive(Debug, Clone, Serialize)]
pub struct SecretHitRow {
    /// Stable React key.
    pub key: String,
    /// `prompt`, `tool output`, `file`, …
    pub r#where: String,
    /// Tilde path.
    pub file: String,
    /// Absolute path.
    pub path: String,
    /// 1-based line.
    pub line: u32,
    /// `agent:id` of the session the file belongs to.
    pub session_key: Option<String>,
    /// Title or first prompt of that session.
    pub session_label: Option<String>,
    /// The line with the credential masked.
    pub preview: String,
}

/// One number with a name.
#[derive(Debug, Clone, Serialize)]
pub struct Stat {
    /// `Commands`.
    pub label: String,
    /// `42`.
    pub value: String,
}

/// What one session did.
#[derive(Debug, Clone, Serialize)]
pub struct AuditPayload {
    /// `Codex · ~/project · 12 turns`.
    pub header: String,
    /// Title or first prompt.
    pub title: String,
    /// Commands, writes, reads, fetches, searches, risky.
    pub counts: Vec<Stat>,
    /// The actions that deserve a look.
    pub risky: Vec<ActionRow>,
    /// Every action in order.
    pub actions: Vec<ActionRow>,
    /// Distinct commands with how often they ran.
    pub commands: Vec<CommandRow>,
    /// Files the session wrote.
    pub files_written: Vec<String>,
    /// Files the session read.
    pub files_read: Vec<String>,
    /// URLs the session fetched.
    pub urls: Vec<String>,
}

/// One tool call.
#[derive(Debug, Clone, Serialize)]
pub struct ActionRow {
    /// Stable React key.
    pub key: String,
    /// Position in the session.
    pub index: u32,
    /// `HH:MM` as recorded, or empty.
    pub time: String,
    /// `command`, `write`, `read`, …
    pub kind: String,
    /// The tool's name.
    pub tool: String,
    /// The command line, path, or URL.
    pub detail: Option<String>,
    /// Why it deserves a look.
    pub risks: Vec<String>,
}

/// A command and how often it ran.
#[derive(Debug, Clone, Serialize)]
pub struct CommandRow {
    /// The command line.
    pub text: String,
    /// Times it ran.
    pub count: u32,
}

/// Sessions the scan covers: `agent`'s, or all.
#[must_use]
pub fn select(sessions: &[Session], request: &SecretsRequest) -> Vec<Session> {
    sessions
        .iter()
        .filter(|s| request.agent.as_ref().is_none_or(|a| &s.agent == a))
        .cloned()
        .collect()
}

/// Labels for a scan over `sessions` (the slice it was computed from); `log` marks the
/// groups that are new.
#[must_use]
pub fn secrets_payload(
    report: &SecretReport,
    sessions: &[Session],
    duration_ms: u64,
    home: Option<&Path>,
    log: &ScanLog,
    status: ScanStatus,
) -> SecretsPayload {
    let high = report
        .groups
        .iter()
        .filter(|g| g.confidence == Confidence::High)
        .count();
    let mut notes = report.notes.clone();
    if report.unreadable > 0 {
        notes.push(format!(
            "{} could not be read",
            plural(report.unreadable, "file")
        ));
    }
    SecretsPayload {
        summary: summary_label(report.groups.len(), report.hit_count()),
        detail: detail_label(report.bytes, report.files_scanned, duration_ms),
        high: u32::try_from(high).unwrap_or(u32::MAX),
        groups: report
            .groups
            .iter()
            .map(|g| group_row(g, sessions, home, log))
            .collect(),
        notes,
        status,
    }
}

fn group_row(
    group: &SecretGroup,
    sessions: &[Session],
    home: Option<&Path>,
    log: &ScanLog,
) -> SecretGroupRow {
    let kind = group.kind.label();
    SecretGroupRow {
        key: format!("{}:{kind}", group.fingerprint),
        fingerprint: group.fingerprint.clone(),
        kind: kind.to_owned(),
        label: group.label.clone(),
        key_name: group.key.clone(),
        confidence: match group.confidence {
            Confidence::High => "high",
            Confidence::Medium => "medium",
        }
        .to_owned(),
        places: clamp(group.hits.len()),
        sessions: clamp(group.sessions),
        files: clamp(group.files),
        hits: group
            .hits
            .iter()
            .take(HITS_PER_GROUP)
            .enumerate()
            .map(|(i, h)| hit_row(&group.fingerprint, i, h, sessions, home))
            .collect(),
        more: clamp(group.hits.len().saturating_sub(HITS_PER_GROUP)),
        session_keys: chat_keys(group, sessions),
        is_new: log.is_new(&group.fingerprint),
    }
}

/// The record's state for the Secrets header at `now_ms`.
#[must_use]
pub fn scan_status(log: &ScanLog, setting: HygieneScan, running: bool, now_ms: u64) -> ScanStatus {
    let last = log.latest().map(|latest| {
        let head = match log.latest_scheduled() {
            Some(s) => format!("Last scheduled scan {}", when_label(s.at_ms)),
            None => format!("Last scan {}", when_label(latest.at_ms)),
        };
        let tail = match log.baseline_ms() {
            _ if log.runs.len() == 1 => "the baseline for what counts as new".to_owned(),
            Some(b) => match log.new_in_latest() {
                0 => format!("nothing new since {}", when_label(b)),
                n => format!("{n} new since {}", when_label(b)),
            },
            None => String::new(),
        };
        if tail.is_empty() {
            head
        } else {
            format!("{head} · {tail}")
        }
    });
    ScanStatus {
        last,
        schedule: schedule_label(setting, log.latest().map(|r| r.at_ms), running, now_ms),
        running,
    }
}

/// `Scheduled: daily · next in about 5 h`, `Scheduled scans are off`.
fn schedule_label(
    setting: HygieneScan,
    last_ms: Option<u64>,
    running: bool,
    now_ms: u64,
) -> String {
    let Some(secs) = setting.seconds() else {
        return "Scheduled scans are off".to_owned();
    };
    let every = match setting {
        HygieneScan::SixHours => "every 6 h",
        HygieneScan::Daily => "daily",
        HygieneScan::Weekly => "weekly",
        HygieneScan::Off => "off",
    };
    if running {
        return format!("Scheduled: {every} · scanning now");
    }
    let next = last_ms
        .map(|l| l.saturating_add(secs.saturating_mul(1000)))
        .filter(|&n| n > now_ms);
    match next {
        Some(n) => format!(
            "Scheduled: {every} · next in about {}",
            span_label(n - now_ms)
        ),
        None => format!("Scheduled: {every} · next within a few minutes"),
    }
}

/// `40 min`, `5 h`, `3 days`, rounded up so it never reads `0`.
fn span_label(ms: u64) -> String {
    const MIN: u64 = 60 * 1000;
    const HOUR: u64 = 60 * MIN;
    const DAY: u64 = 24 * HOUR;
    if ms < HOUR {
        format!("{} min", ms.div_ceil(MIN).max(1))
    } else if ms < 2 * DAY {
        format!("{} h", ms.div_ceil(HOUR))
    } else {
        format!("{} days", ms.div_ceil(DAY))
    }
}

/// `Wed 3 Dec 10:42` in the local time zone.
fn when_label(ms: u64) -> String {
    local_format(ms, "%a %-d %b %H:%M")
}

/// Distinct session keys of `group`'s hits, in first-seen order.
fn chat_keys(group: &SecretGroup, sessions: &[Session]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for hit in &group.hits {
        if let Some(session) = hit.location.session.and_then(|i| sessions.get(i)) {
            let key = session_key(session);
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

fn hit_row(
    fingerprint: &str,
    index: usize,
    hit: &SecretHit,
    sessions: &[Session],
    home: Option<&Path>,
) -> SecretHitRow {
    let loc = &hit.location;
    let session = loc.session.and_then(|i| sessions.get(i));
    SecretHitRow {
        key: format!("{fingerprint}:{index}"),
        r#where: loc.r#where.label().to_owned(),
        file: tilde(&loc.file, home),
        path: loc.file.display().to_string(),
        line: loc.line,
        session_key: session.map(session_key),
        session_label: session.map(label_of),
        preview: hit.preview.clone(),
    }
}

/// `12 credentials in 291 places`.
fn summary_label(groups: usize, places: usize) -> String {
    if groups == 0 {
        return "No credentials found".to_owned();
    }
    format!(
        "{} in {}",
        plural(groups, "credential"),
        plural(places, "place")
    )
}

/// `786.0 MB in 1,297 files · 1.5 s`.
#[allow(clippy::cast_precision_loss)] // display only
fn detail_label(bytes: u64, files: usize, duration_ms: u64) -> String {
    format!(
        "{} in {} · {:.1} s",
        size_label(bytes),
        plural(files, "file"),
        duration_ms as f64 / 1000.0
    )
}

/// `1 file`, `1,297 files`.
fn plural(n: usize, noun: &str) -> String {
    let digits = n.to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("{grouped} {noun}{}", if n == 1 { "" } else { "s" })
}

fn clamp(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The session's title, else its first prompt, else `Untitled`; cut to one short line.
fn label_of(session: &Session) -> String {
    let text = session
        .title
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .or(session.first_prompt.as_deref())
        .unwrap_or("Untitled");
    truncate(text)
}

fn truncate(text: &str) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= LABEL_CHARS {
        return one_line;
    }
    let cut: String = one_line.chars().take(LABEL_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Labels for one session's audit.
#[must_use]
pub fn audit_payload(session: &Session, audit: &Audit, home: Option<&Path>) -> AuditPayload {
    let stat = |label: &str, n: u32| Stat {
        label: label.to_owned(),
        value: count_label(u64::from(n)),
    };
    let c = &audit.counts;
    let rows: Vec<ActionRow> = audit.actions.iter().map(action_row).collect();
    let risky = audit
        .risky
        .iter()
        .filter_map(|&i| rows.get(i).cloned())
        .collect();
    AuditPayload {
        header: header_label(session, audit.turns, home),
        title: label_of(session),
        counts: vec![
            stat("Commands", c.commands),
            stat("Writes", c.writes),
            stat("Reads", c.reads),
            stat("Fetches", c.fetches),
            stat("Searches", c.searches),
            stat("Risky", c.risky),
        ],
        risky,
        actions: rows,
        commands: audit
            .commands
            .iter()
            .map(|c| CommandRow {
                text: c.text.clone(),
                count: c.count,
            })
            .collect(),
        files_written: audit.files_written.clone(),
        files_read: audit.files_read.clone(),
        urls: audit.urls.clone(),
    }
}

/// `Codex · ~/project · 12 turns`.
fn header_label(session: &Session, turns: u32, home: Option<&Path>) -> String {
    let project = session
        .cwd
        .as_deref()
        .map_or_else(|| project_label(None), |c| tilde(c, home));
    let turns = plural(turns as usize, "turn");
    format!("{} · {project} · {turns}", session.agent.label())
}

fn action_row(a: &Action) -> ActionRow {
    ActionRow {
        key: format!("a{}", a.index),
        index: clamp(a.index),
        time: time_label(a.at.as_deref()),
        kind: a.kind.label().to_owned(),
        tool: a.tool.clone(),
        detail: a.detail.clone(),
        risks: a.risks.iter().map(|r| r.label().to_owned()).collect(),
    }
}

/// `HH:MM` in the local time zone from an RFC 3339 timestamp (`2026-10-09T14:32:11Z`).
/// When the timestamp does not parse, the `HH:MM` as the vendor wrote it; empty when it
/// does not look like a timestamp at all.
fn time_label(at: Option<&str>) -> String {
    at.and_then(|t| {
        if let Some(ms) = rfc3339_ms(t) {
            return Some(local_format(ms, "%H:%M"));
        }
        let (date, time) = t.split_once('T')?;
        let hm = time.get(..5)?;
        (date.len() == 10 && hm.as_bytes().get(2) == Some(&b':')).then(|| hm.to_owned())
    })
    .unwrap_or_default()
}

/* --- risks ------------------------------------------------------------------------- */

/// Rows sent to the WebView; the rest is counted in `more`.
const MAX_RISK_ROWS: usize = 500;
/// One day in milliseconds.
const DAY_MS: u64 = 86_400_000;

/// What the Risks section asks for.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RisksRequest {
    /// The window in days (1, 7, or 30); 0 means the default, 7.
    #[serde(default)]
    pub days: u32,
    /// Only this risk.
    pub risk: Option<Risk>,
    /// Only this agent.
    pub agent: Option<Agent>,
    /// Only this project folder (a `RiskFacet.value` from `projects`).
    pub project: Option<String>,
}

/// Risky actions across sessions.
#[derive(Debug, Clone, Serialize)]
pub struct RisksPayload {
    /// `14 risky actions in 6 sessions in the last 7 days`.
    pub summary: String,
    /// `212 sessions read · 0.4 s`.
    pub detail: String,
    /// The window in days these rows cover.
    pub days: u32,
    /// Newest first.
    pub rows: Vec<RiskRowView>,
    /// Matching rows not sent.
    pub more: usize,
    /// One chip per risk with actions; the count ignores the risk filter.
    pub risks: Vec<RiskFacet>,
    /// One chip per agent; the count ignores the agent filter.
    pub agents: Vec<RiskFacet>,
    /// One chip per project folder; the count ignores the project filter.
    pub projects: Vec<RiskFacet>,
    /// Anything the feed could not do.
    pub notes: Vec<String>,
}

/// A filter chip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RiskFacet {
    /// What the request takes back (`destructive`, `claude-code`, a folder path).
    pub value: String,
    /// `deletes recursively`, `Claude Code`, `portkit`.
    pub label: String,
    /// The folder as `~/a/b` for projects; `None` otherwise.
    pub detail: Option<String>,
    /// Actions.
    pub count: u32,
}

/// One row of the feed.
#[derive(Debug, Clone, Serialize)]
pub struct RiskRowView {
    /// Stable React key: `agent:id#index`.
    pub key: String,
    /// The session, as `audit_session` takes it.
    pub session_key: String,
    /// The session's title or first prompt.
    pub session_label: String,
    /// The action's position in that session (the Audit row to highlight).
    pub index: u32,
    /// `Claude Code`.
    pub agent: String,
    /// `portkit`.
    pub project: String,
    /// `~/Desktop/portkit`.
    pub folder: Option<String>,
    /// `command`, `write`, `read`, …
    pub kind: String,
    /// The tool's name.
    pub tool: String,
    /// The command, path, or URL (masked), else the tool's name.
    pub detail: String,
    /// Risk labels.
    pub risks: Vec<String>,
    /// Times the session did exactly this in the window.
    pub count: u32,
    /// `Wed 3 Dec 10:42`, or the day alone when the vendor recorded no time.
    pub when: String,
    /// `2h`, `3d`.
    pub age: String,
    /// When it ran (ms since the epoch), for per-day counts; `None` when the vendor
    /// recorded no time.
    pub at_ms: Option<u64>,
}

/// Each session's risky actions, kept while the session's file is unchanged.
pub type RiskCache = crate::util::SessionDerivedCache<SessionRisks>;

/// The window in days a request asks for (0 means the default).
#[must_use]
pub fn risk_days(request: &RisksRequest) -> u32 {
    if request.days == 0 {
        DEFAULT_DAYS
    } else {
        request.days
    }
}

/// Start of the window: `days` before `now_ms`.
#[must_use]
pub fn risk_since(days: u32, now_ms: u64) -> u64 {
    now_ms.saturating_sub(u64::from(days) * DAY_MS)
}

/// The feed's filters for a request.
#[must_use]
pub fn risk_options(request: &RisksRequest, now_ms: u64) -> risks::RiskOptions {
    risks::RiskOptions {
        since_ms: Some(risk_since(risk_days(request), now_ms)),
        risk: request.risk,
        agent: request.agent.clone(),
        project: request
            .project
            .as_deref()
            .filter(|p| !p.is_empty())
            .map(PathBuf::from),
        limit: MAX_RISK_ROWS,
    }
}

/// Labels for the feed.
#[must_use]
pub fn risks_payload(
    feed: &RiskFeed,
    sessions: &[Session],
    days: u32,
    duration_ms: u64,
    now_ms: u64,
    home: Option<&Path>,
) -> RisksPayload {
    let window = if days == 1 {
        "in the last day".to_owned()
    } else {
        format!("in the last {days} days")
    };
    let summary = if feed.total == 0 {
        format!("No risky actions {window}")
    } else {
        format!(
            "{} in {} {window}",
            plural(feed.actions as usize, "risky action"),
            plural(feed.sessions, "session")
        )
    };
    let detail = format!(
        "{} read · {:.1} s",
        plural(feed.scanned + feed.unreadable, "session"),
        Duration::from_millis(duration_ms).as_secs_f64()
    );
    RisksPayload {
        summary,
        detail,
        days,
        rows: feed
            .rows
            .iter()
            .filter_map(|r| risk_row(r, sessions, now_ms, home))
            .collect(),
        more: feed.total.saturating_sub(feed.rows.len()),
        risks: feed
            .by_risk
            .iter()
            .map(|c| RiskFacet {
                value: serde_value(&c.risk),
                label: c.risk.label().to_owned(),
                detail: None,
                count: c.count,
            })
            .collect(),
        agents: feed
            .by_agent
            .iter()
            .map(|c| RiskFacet {
                value: serde_value(&c.agent),
                label: c.agent.label(),
                detail: None,
                count: c.count,
            })
            .collect(),
        projects: feed
            .by_project
            .iter()
            .filter_map(|c| {
                let dir = c.project.as_deref()?;
                Some(RiskFacet {
                    value: dir.to_string_lossy().into_owned(),
                    label: project_label(Some(dir)),
                    detail: Some(tilde(dir, home)),
                    count: c.count,
                })
            })
            .collect(),
        notes: feed.notes.clone(),
    }
}

fn risk_row(
    r: &RiskRow,
    sessions: &[Session],
    now_ms: u64,
    home: Option<&Path>,
) -> Option<RiskRowView> {
    let session = sessions.get(r.session)?;
    let key = session_key(session);
    Some(RiskRowView {
        key: format!("{key}#{}", r.index),
        session_label: label_of(session),
        session_key: key,
        index: clamp(r.index),
        agent: r.agent.label(),
        project: project_label(r.cwd.as_deref()),
        folder: r.cwd.as_deref().map(|d| tilde(d, home)),
        kind: r.kind.label().to_owned(),
        tool: r.tool.clone(),
        detail: strip_control(r.detail.as_deref().unwrap_or(&r.tool)),
        risks: r.risks.iter().map(|k| k.label().to_owned()).collect(),
        count: r.count,
        when: match r.at_ms {
            Some(ms) if r.timed => local_format(ms, "%a %-d %b %H:%M"),
            Some(ms) => local_format(ms, "%a %-d %b"),
            None => String::new(),
        },
        age: r
            .at_ms
            .map_or_else(String::new, |ms| human_age(now_ms / 1000, ms / 1000)),
        at_ms: r.at_ms,
    })
}

/// The serde name of a unit enum value (`destructive`, `claude-code`).
fn serde_value<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_names_the_last_scan_and_what_is_new() {
        use yardmaster_agents::hygiene::{ScanRun, ScannedGroup, SecretKind};
        const HOUR: u64 = 60 * 60 * 1000;
        let at = 1_000 * HOUR;
        let g = |fp: &str| ScannedGroup {
            fingerprint: fp.to_owned(),
            kind: SecretKind::KnownToken,
            confidence: Confidence::High,
            label: "GitHub token".to_owned(),
        };
        let run = |at_ms: u64, groups: Vec<ScannedGroup>| ScanRun {
            at_ms,
            scheduled: true,
            groups,
            ..ScanRun::default()
        };

        let empty = scan_status(&ScanLog::default(), HygieneScan::Off, false, at);
        assert_eq!(empty.last, None);
        assert_eq!(empty.schedule, "Scheduled scans are off");

        let mut log = ScanLog::default();
        log.record(run(at, vec![g("aaaaaaaaaaaa")]));
        let first = scan_status(&log, HygieneScan::Daily, false, at + HOUR);
        assert_eq!(
            first.last.as_deref(),
            Some(
                format!(
                    "Last scheduled scan {} · the baseline for what counts as new",
                    when_label(at)
                )
                .as_str()
            )
        );
        assert_eq!(first.schedule, "Scheduled: daily · next in about 23 h");

        let later = at + 24 * HOUR;
        log.record(run(later, vec![g("aaaaaaaaaaaa"), g("bbbbbbbbbbbb")]));
        let second = scan_status(&log, HygieneScan::Daily, false, later + 30 * 60 * 1000);
        assert_eq!(
            second.last.as_deref(),
            Some(
                format!(
                    "Last scheduled scan {} · 1 new since {}",
                    when_label(later),
                    when_label(at)
                )
                .as_str()
            )
        );
        let running = scan_status(&log, HygieneScan::SixHours, true, later);
        assert_eq!(running.schedule, "Scheduled: every 6 h · scanning now");
        let overdue = scan_status(&log, HygieneScan::SixHours, false, later + 7 * HOUR);
        assert_eq!(
            overdue.schedule,
            "Scheduled: every 6 h · next within a few minutes"
        );
    }

    #[test]
    fn spans_round_up() {
        assert_eq!(span_label(1), "1 min");
        assert_eq!(span_label(59 * 60 * 1000), "59 min");
        assert_eq!(span_label(5 * 60 * 60 * 1000), "5 h");
        assert_eq!(span_label(6 * 24 * 60 * 60 * 1000), "6 days");
    }

    #[test]
    fn summary_counts_and_pluralises() {
        assert_eq!(summary_label(0, 0), "No credentials found");
        assert_eq!(summary_label(1, 1), "1 credential in 1 place");
        assert_eq!(summary_label(12, 291), "12 credentials in 291 places");
    }

    #[test]
    fn detail_groups_thousands() {
        assert_eq!(
            detail_label(786 * 1024 * 1024, 1297, 1500),
            "786.0 MB in 1,297 files · 1.5 s"
        );
    }

    #[test]
    fn times_are_local_or_sliced_or_empty() {
        let at = "2026-10-09T14:32:11.120Z";
        let local = rfc3339_ms(at).map(|ms| local_format(ms, "%H:%M"));
        assert_eq!(Some(time_label(Some(at))), local);
        // Unparseable but shaped like a timestamp: the written HH:MM.
        assert_eq!(time_label(Some("2026-10-09T14:32:11")), "14:32");
        assert_eq!(time_label(Some("yesterday")), "");
        assert_eq!(time_label(None), "");
    }

    #[test]
    fn long_labels_are_cut_on_one_line() {
        let long = "word ".repeat(30);
        let cut = truncate(&long);
        assert!(cut.chars().count() <= LABEL_CHARS);
        assert!(cut.ends_with('…'));
        assert_eq!(truncate("a\n  b"), "a b");
    }

    #[test]
    fn header_names_agent_project_and_turns() {
        let s = Session::new(
            Agent::Codex,
            "x".into(),
            std::path::PathBuf::from("x.jsonl"),
        );
        assert_eq!(
            header_label(&s, 1, None),
            "Codex · No folder recorded · 1 turn"
        );
    }

    #[test]
    fn the_risk_feed_gets_labels_and_filter_values() {
        use yardmaster_agents::hygiene::risks::{AgentCount, ProjectCount, RiskCount};
        use yardmaster_agents::hygiene::ActionKind;

        let mut s = Session::new(
            Agent::ClaudeCode,
            "abc".into(),
            std::path::PathBuf::from("x.jsonl"),
        );
        s.cwd = Some(PathBuf::from("/home/me/portkit"));
        s.title = Some("Clean the build".into());
        let row = RiskRow {
            session: 0,
            agent: Agent::ClaudeCode,
            cwd: s.cwd.clone(),
            index: 7,
            at_ms: Some(1_000_000),
            timed: true,
            kind: ActionKind::Command,
            tool: "Bash".into(),
            detail: Some("rm -rf target\u{7}".into()),
            risks: vec![Risk::Destructive],
            count: 3,
        };
        let feed = RiskFeed {
            rows: vec![row],
            total: 2,
            actions: 4,
            sessions: 1,
            scanned: 5,
            by_risk: vec![RiskCount {
                risk: Risk::PipeToShell,
                count: 4,
            }],
            by_agent: vec![AgentCount {
                agent: Agent::ClaudeCode,
                count: 4,
            }],
            by_project: vec![
                ProjectCount {
                    project: Some(PathBuf::from("/home/me/portkit")),
                    count: 4,
                },
                ProjectCount {
                    project: None,
                    count: 1,
                },
            ],
            ..RiskFeed::default()
        };
        let home = PathBuf::from("/home/me");
        let p = risks_payload(&feed, &[s], 7, 400, 1_000_000 + 7_200_000, Some(&home));
        assert_eq!(p.summary, "4 risky actions in 1 session in the last 7 days");
        assert_eq!(p.detail, "5 sessions read · 0.4 s");
        assert_eq!(p.more, 1);
        let r = &p.rows[0];
        assert_eq!(r.key, format!("{}#7", r.session_key));
        assert_eq!(r.session_label, "Clean the build");
        assert_eq!(r.detail, "rm -rf target");
        assert_eq!(r.risks, ["deletes recursively"]);
        assert_eq!(
            (r.project.as_str(), r.folder.as_deref()),
            ("portkit", Some("~/portkit"))
        );
        assert_eq!(p.risks[0].value, "pipe_to_shell");
        assert_eq!(p.agents[0].value, "claude-code");
        assert_eq!(
            p.projects.len(),
            1,
            "a session without a folder is no filter"
        );
        assert_eq!(p.projects[0].value, "/home/me/portkit");

        let empty = risks_payload(&RiskFeed::default(), &[], 1, 0, 0, None);
        assert_eq!(empty.summary, "No risky actions in the last day");
        let req = RisksRequest::default();
        assert_eq!(risk_days(&req), 7);
        assert_eq!(risk_options(&req, 10 * DAY_MS).since_ms, Some(3 * DAY_MS));
    }
}
