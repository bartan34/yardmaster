//! Live agent sessions for the Now view, the tray, and notifications.
//!
//! Like `view` for ports: every label is computed here from `yardmaster-agents`, the
//! WebView only renders. The poller compares a stable signature between scans so CPU
//! jitter never re-renders, and decides which state changes deserve a notification.
//! Leftovers (process trees whose session ended) and the result of ending a session or
//! sweeping are labelled here too.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use serde::Serialize;
use yardmaster_agents::usage::local_format;
use yardmaster_agents::{Leftover, LeftoverReason, LiveScan, LiveSession, LiveStatus, Worktree};
use yardmaster_core::{Agent, AppSettings, KillOutcome, StopReport};

use crate::poller::Notice;
use crate::sessions::tilde;

/// Entry point of sessions hosted by the Claude desktop app, which notifies on its own.
const CLAUDE_DESKTOP_ENTRYPOINT: &str = "claude-desktop";

/// At most this many agent notifications per scan.
const MAX_NOTICES: usize = 3;

/// Everything the Now view and the tray need about live sessions.
#[derive(Debug, Clone, Default, Serialize)]
pub struct AgentsPayload {
    /// When the scan ran, milliseconds since the Unix epoch.
    pub taken_at_ms: u64,
    /// Live sessions, Claude Code first, then by start time.
    pub rows: Vec<AgentRow>,
    /// Sessions blocked on the user.
    pub waiting: usize,
    /// `2 agents · 1 waiting`, empty when nothing runs.
    pub summary: String,
    /// Process trees left behind by ended sessions, largest first.
    pub leftovers: Vec<LeftoverRow>,
    /// How many leftovers "Stop all" would stop.
    pub sweepable: usize,
    /// `2 left behind · 380 MB`, empty when there are none.
    pub leftover_summary: String,
    /// Sessions that ended today while Yardmaster watched, newest first (filled in by
    /// the poller, which sees them go).
    pub ended: Vec<EndedRow>,
    /// Live sessions per usage agent (the Gemini app under Gemini CLI), keyed like
    /// limits rows, for the Now tab's "Usage & limits"; agents with none left out.
    pub per_agent: Vec<AgentRunning>,
}

/// How many sessions of one agent are live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentRunning {
    /// The id limits rows carry (`usage_view::limits_key` of the usage agent).
    pub key: String,
    /// Live sessions.
    pub running: usize,
    /// Of those, blocked on the user.
    pub waiting: usize,
}

/// Live sessions counted per usage agent, in the order agents first appear in `rows`.
#[must_use]
pub fn per_agent(rows: &[AgentRow]) -> Vec<AgentRunning> {
    let mut out: Vec<AgentRunning> = Vec::new();
    for r in rows {
        let key =
            crate::usage_view::limits_key(&yardmaster_agents::usage::usage_agent(&r.live.agent));
        let waiting = usize::from(r.live.status == LiveStatus::Waiting);
        if let Some(a) = out.iter_mut().find(|a| a.key == key) {
            a.running += 1;
            a.waiting += waiting;
        } else {
            out.push(AgentRunning {
                key,
                running: 1,
                waiting,
            });
        }
    }
    out
}

/// Most sessions kept in [`AgentsPayload::ended`].
pub const ENDED_KEPT: usize = 12;

/// A session that ended today while Yardmaster was running.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EndedRow {
    /// The live row's key when it ended.
    pub key: String,
    /// Which agent, for its colour.
    pub agent: Agent,
    /// `Claude Code`.
    pub agent_label: String,
    /// Session title, else the project name, else the agent.
    pub title: String,
    /// Last path component of the working directory.
    pub project: Option<String>,
    /// When it was first seen gone, milliseconds since the Unix epoch.
    pub ended_at_ms: u64,
    /// `Ended 14:32`.
    pub ended: String,
}

/// The sessions in `prev` whose process is gone from `next`, as ended at `now_ms`.
/// Keyed by process, so a session that only changed its id (`/clear`) has not ended.
#[must_use]
pub fn ended_between(prev: &[AgentRow], next: &[AgentRow], now_ms: u64) -> Vec<EndedRow> {
    prev.iter()
        .filter(|p| !next.iter().any(|n| n.live.pid == p.live.pid))
        .map(|p| EndedRow {
            key: p.key.clone(),
            agent: p.live.agent.clone(),
            agent_label: p.display.agent.clone(),
            title: p.display.title.clone(),
            project: p.display.project.clone(),
            ended_at_ms: now_ms,
            ended: format!("Ended {}", local_format(now_ms, "%H:%M")),
        })
        .collect()
}

/// `kept` plus `new`, newest first, only those that ended on `now_ms`'s local day, at
/// most [`ENDED_KEPT`].
#[must_use]
pub fn merge_ended(kept: &[EndedRow], new: Vec<EndedRow>, now_ms: u64) -> Vec<EndedRow> {
    let today = local_format(now_ms, "%Y-%m-%d");
    let mut all = new;
    all.extend(kept.iter().cloned());
    all.retain(|e| local_format(e.ended_at_ms, "%Y-%m-%d") == today);
    all.sort_by_key(|e| std::cmp::Reverse(e.ended_at_ms));
    all.truncate(ENDED_KEPT);
    all
}

/// One leftover plus its labels.
#[derive(Debug, Clone, Serialize)]
pub struct LeftoverRow {
    /// Stable key across scans: `pid:start-time`.
    pub key: String,
    /// Labels for the list.
    pub display: LeftoverDisplay,
    /// The raw leftover.
    pub leftover: Leftover,
}

/// Labels for one leftover.
#[derive(Debug, Clone, Serialize)]
pub struct LeftoverDisplay {
    /// `Claude Code`.
    pub agent: String,
    /// Redacted command line of the root process.
    pub command: String,
    /// Last path component of the working directory.
    pub project: Option<String>,
    /// Working directory, home shortened to `~`.
    pub folder: Option<String>,
    /// `1 process · 24 MB`.
    pub meta: String,
    /// Ports held by the tree.
    pub ports: Vec<u16>,
    /// `Session ended`, `Session unclear`, `Protected (postgres)`.
    pub state: String,
    /// One sentence on why it is listed and what Stop does.
    pub explain: String,
    /// Offered for a one-off Stop (not protected, the user's own).
    pub stoppable: bool,
    /// Also included in "Stop all" (its session has definitely ended).
    pub sweepable: bool,
}

/// What ending a session or sweeping did, as one line for the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StopSummary {
    /// `done`, `still_running`, `refused`, or `denied`.
    pub result: &'static str,
    /// `Stopped 3 processes in 40 ms`.
    pub message: String,
    /// A forceful retry may help (something ignored SIGTERM).
    pub can_force: bool,
}

/// One live session plus its labels.
#[derive(Debug, Clone, Serialize)]
pub struct AgentRow {
    /// Stable key across scans: `pid:session-id`.
    pub key: String,
    /// Labels for the list.
    pub display: AgentDisplay,
    /// The raw session.
    pub live: LiveSession,
}

/// Labels for one live session.
#[derive(Debug, Clone, Serialize)]
pub struct AgentDisplay {
    /// `Claude Code`.
    pub agent: String,
    /// Session title, else the project name, else the agent.
    pub title: String,
    /// The session can be ended from here (not hosted by the Claude desktop app).
    pub can_end: bool,
    /// Last path component of the working directory.
    pub project: Option<String>,
    /// Working directory, home shortened to `~`.
    pub folder: Option<String>,
    /// `working`, `waiting`, `idle`, `unknown`; mirrors [`LiveStatus`].
    pub status: LiveStatus,
    /// `Working`, `Waiting for you`, `Idle`, `Running`.
    pub status_label: String,
    /// `for 4 minutes`, when the vendor records when the state changed.
    pub since: Option<String>,
    /// `in Claude Desktop`, `in a terminal`, `in VS Code`.
    pub host: Option<String>,
    /// The terminal or editor hosting the session: `iTerm2`, `VS Code`.
    pub terminal: Option<String>,
    /// The session's terminal is known, so it can be brought to the front.
    pub can_focus: bool,
    /// `worktree feature/x`, `worktree (detached HEAD)`; set for linked git worktrees.
    pub worktree: Option<String>,
    /// `of web-app`: the repository folder a worktree belongs to.
    pub worktree_detail: Option<String>,
    /// `5 processes · 520 MB · 7% CPU`; CPU only from 1 %.
    pub meta: String,
    /// Ports held by the session's process tree.
    pub ports: Vec<u16>,
}

/// Build the payload from a scan.
#[must_use]
pub fn payload(scan: &LiveScan, home: Option<&Path>) -> AgentsPayload {
    let mut ordered: Vec<&LiveSession> = scan.sessions.iter().collect();
    // Stable sort: sessions that need attention first, then newest activity first;
    // ties keep the scan's order so rows do not jump between polls.
    ordered.sort_by_key(|s| (!is_active(s.status), std::cmp::Reverse(activity_ms(s))));
    let rows: Vec<AgentRow> = ordered
        .into_iter()
        .map(|s| row(s, scan.taken_at_ms, home))
        .collect();
    let waiting = scan.waiting();
    let leftovers: Vec<LeftoverRow> = scan
        .leftovers
        .iter()
        .map(|l| leftover_row(l, home))
        .collect();
    let sweepable = leftovers.iter().filter(|l| l.display.sweepable).count();
    AgentsPayload {
        taken_at_ms: scan.taken_at_ms,
        summary: summary(rows.len(), waiting),
        waiting,
        leftover_summary: leftover_summary(&scan.leftovers),
        sweepable,
        leftovers,
        ended: Vec::new(),
        per_agent: per_agent(&rows),
        rows,
    }
}

/// Working and waiting sessions rank above idle and unknown ones.
fn is_active(status: LiveStatus) -> bool {
    matches!(status, LiveStatus::Working | LiveStatus::Waiting)
}

/// Last known activity: when the current status began, else when the session started.
fn activity_ms(s: &LiveSession) -> u64 {
    s.status_since_ms.or(s.started_at_ms).unwrap_or(0)
}

fn leftover_summary(leftovers: &[Leftover]) -> String {
    if leftovers.is_empty() {
        return String::new();
    }
    let bytes = leftovers
        .iter()
        .fold(0u64, |acc, l| acc.saturating_add(l.footprint.memory_bytes));
    format!("{} left behind · {}", leftovers.len(), memory_label(bytes))
}

fn leftover_row(l: &Leftover, home: Option<&Path>) -> LeftoverRow {
    let agent = l.agent.label();
    let processes = l.footprint.pids.len();
    let session = l.session_id.as_deref().map_or_else(
        || format!("a {agent} session"),
        |id| format!("{agent} session {id}"),
    );
    let (state, explain) = if let Some(matched) = &l.protected {
        (
            format!("Protected ({matched})"),
            format!("Started by {session}, which has ended. On the protected list, so it is never stopped from here."),
        )
    } else if !l.process.same_user {
        (
            "Another user".to_owned(),
            "Owned by another user, so it is never stopped from here.".to_owned(),
        )
    } else {
        match l.reason {
            LeftoverReason::SessionEnded => (
                "Session ended".to_owned(),
                format!("Started by {session}, which is no longer running. Stop sends SIGTERM to it and its children."),
            ),
            LeftoverReason::SessionUnknown => (
                "Session unclear".to_owned(),
                format!("Started by {session}. Another {agent} session is running and might still use it, so it is not in Stop all."),
            ),
        }
    };
    LeftoverRow {
        key: format!("{}:{}", l.process.pid, l.process.started_at.unwrap_or(0)),
        display: LeftoverDisplay {
            command: l.command.clone(),
            project: l
                .cwd
                .as_deref()
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().into_owned()),
            folder: l.cwd.as_deref().map(|c| tilde(c, home)),
            meta: format!(
                "{processes} process{} · {}",
                if processes == 1 { "" } else { "es" },
                memory_label(l.footprint.memory_bytes),
            ),
            ports: l.footprint.ports.clone(),
            state,
            explain,
            stoppable: l.protected.is_none() && l.process.same_user,
            sweepable: l.sweepable(),
            agent,
        },
        leftover: l.clone(),
    }
}

/// One line for the result of ending a session or stopping leftovers.
#[must_use]
pub fn stop_summary(reports: &[StopReport]) -> StopSummary {
    let mut gone = 0usize;
    let mut forced = false;
    let mut alive = 0usize;
    let mut denied = 0usize;
    let mut refused = None;
    let mut elapsed = 0u64;
    for r in reports {
        elapsed = elapsed.saturating_add(r.elapsed_ms);
        let outcomes = std::iter::once(&r.outcome).chain(r.children.iter().map(|c| &c.outcome));
        for o in outcomes {
            match o {
                KillOutcome::AlreadyGone | KillOutcome::Terminated => gone += 1,
                KillOutcome::Forced => {
                    gone += 1;
                    forced = true;
                }
                KillOutcome::StillRunning => alive += 1,
                KillOutcome::PermissionDenied => denied += 1,
                KillOutcome::Refused { reason } => {
                    refused.get_or_insert_with(|| reason.describe());
                }
            }
        }
    }
    let processes = |n: usize| format!("{n} process{}", if n == 1 { "" } else { "es" });
    if let Some(reason) = refused {
        return StopSummary {
            result: "refused",
            message: format!("Refused: {reason}"),
            can_force: false,
        };
    }
    if alive > 0 {
        return StopSummary {
            result: "still_running",
            message: format!("{} still running after SIGTERM", processes(alive)),
            can_force: true,
        };
    }
    if denied > 0 {
        return StopSummary {
            result: "denied",
            message: format!("Permission denied for {}", processes(denied)),
            can_force: false,
        };
    }
    StopSummary {
        result: "done",
        message: format!(
            "{} {} in {elapsed} ms",
            if forced { "Force-stopped" } else { "Stopped" },
            processes(gone)
        ),
        can_force: false,
    }
}

fn summary(running: usize, waiting: usize) -> String {
    if running == 0 {
        return String::new();
    }
    let mut out = format!("{running} agent{}", if running == 1 { "" } else { "s" });
    if waiting > 0 {
        let _ = write!(out, " · {waiting} waiting");
    }
    out
}

fn row(s: &LiveSession, now_ms: u64, home: Option<&Path>) -> AgentRow {
    let project = s
        .cwd
        .as_deref()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned());
    let agent = s.agent.label();
    let title = s
        .title
        .clone()
        .filter(|t| !t.trim().is_empty())
        .or_else(|| project.clone())
        .unwrap_or_else(|| agent.clone());
    let processes = s.footprint.pids.len();
    let mut meta = format!(
        "{processes} process{} · {}",
        if processes == 1 { "" } else { "es" },
        memory_label(s.footprint.memory_bytes),
    );
    if s.footprint.cpu_percent >= 1.0 {
        let _ = write!(meta, " · {:.0}% CPU", s.footprint.cpu_percent);
    }
    AgentRow {
        key: format!("{}:{}", s.pid, s.session_id.as_deref().unwrap_or("")),
        display: AgentDisplay {
            can_end: s.entrypoint.as_deref() != Some(CLAUDE_DESKTOP_ENTRYPOINT),
            agent,
            title,
            project,
            folder: s.cwd.as_deref().map(|c| tilde(c, home)),
            status: s.status,
            status_label: status_label(s.status).to_owned(),
            since: s
                .status_since_ms
                .filter(|since| *since <= now_ms)
                .map(|since| duration_label(now_ms - since)),
            host: s
                .terminal
                .as_ref()
                .map(|t| format!("in {}", t.label))
                .or_else(|| {
                    s.entrypoint
                        .as_deref()
                        .and_then(host_label)
                        .map(str::to_owned)
                }),
            terminal: s.terminal.as_ref().map(|t| t.label.clone()),
            can_focus: s.terminal.is_some(),
            worktree: s.worktree.as_ref().map(worktree_label),
            worktree_detail: s.worktree.as_ref().and_then(worktree_detail),
            meta,
            ports: s.footprint.ports.clone(),
        },
        live: s.clone(),
    }
}

fn worktree_label(w: &Worktree) -> String {
    match w.branch.as_deref() {
        Some(branch) => format!("worktree {branch}"),
        None => "worktree (detached HEAD)".into(),
    }
}

fn worktree_detail(w: &Worktree) -> Option<String> {
    w.repo
        .file_name()
        .map(|n| format!("of {}", n.to_string_lossy()))
}

fn status_label(status: LiveStatus) -> &'static str {
    match status {
        LiveStatus::Working => "Working",
        LiveStatus::Waiting => "Waiting for you",
        LiveStatus::Idle => "Idle",
        LiveStatus::Unknown => "Running",
    }
}

fn host_label(entrypoint: &str) -> Option<&'static str> {
    match entrypoint {
        "claude-desktop" => Some("in Claude Desktop"),
        "cli" => Some("in a terminal"),
        "claude-vscode" | "vscode" => Some("in VS Code"),
        "app-server" => Some("in the Codex app"),
        _ => None,
    }
}

/// `for 40 seconds`, `for 4 minutes`, `for 2 hours`.
fn duration_label(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => "for under a minute".into(),
        60..=119 => "for 1 minute".into(),
        120..=3599 => format!("for {} minutes", s / 60),
        3600..=7199 => "for 1 hour".into(),
        _ => format!("for {} hours", s / 3600),
    }
}

#[allow(clippy::cast_precision_loss)] // display only
fn memory_label(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

/// Hash of what the list renders, rounded so CPU and memory noise is not a change.
#[must_use]
pub fn signature(payload: &AgentsPayload) -> u64 {
    let mut h = DefaultHasher::new();
    for e in &payload.ended {
        e.key.hash(&mut h);
    }
    for l in &payload.leftovers {
        l.key.hash(&mut h);
        l.display.ports.hash(&mut h);
        l.display.state.hash(&mut h);
        l.leftover.footprint.pids.len().hash(&mut h);
    }
    for r in &payload.rows {
        r.key.hash(&mut h);
        r.display.title.hash(&mut h);
        r.display.status.hash(&mut h);
        r.display.since.hash(&mut h);
        r.display.ports.hash(&mut h);
        r.live.footprint.pids.len().hash(&mut h);
        (r.live.footprint.memory_bytes / (16 * 1024 * 1024)).hash(&mut h);
        // Whole tens of percent: "3% → 4%" is noise, "5% → 60%" is news.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // display bucket
        let cpu = (r.live.footprint.cpu_percent / 10.0).max(0.0) as u32;
        cpu.hash(&mut h);
    }
    h.finish()
}

/// Notices for sessions that just finished a turn or started waiting for the user.
///
/// Only while the popover is hidden, only when enabled, never for sessions hosted by
/// the Claude desktop app (it notifies itself), and only for transitions seen between
/// two scans (a session found already idle is not news).
#[must_use]
pub fn notifications(
    prev: &[AgentRow],
    next: &[AgentRow],
    settings: &AppSettings,
    visible: bool,
) -> Vec<Notice> {
    if !settings.notify_agents || visible {
        return Vec::new();
    }
    let before: HashMap<&str, LiveStatus> = prev
        .iter()
        .map(|r| (r.key.as_str(), r.display.status))
        .collect();
    let mut out = Vec::new();
    for r in next {
        if r.live.entrypoint.as_deref() == Some(CLAUDE_DESKTOP_ENTRYPOINT) {
            continue;
        }
        let Some(was) = before.get(r.key.as_str()).copied() else {
            continue;
        };
        let now = r.display.status;
        let title = match (was, now) {
            (w, LiveStatus::Waiting) if w != LiveStatus::Waiting => {
                format!("{} needs you", r.display.agent)
            }
            (LiveStatus::Working, LiveStatus::Idle) => format!("{} finished", r.display.agent),
            _ => continue,
        };
        let body = match &r.display.project {
            Some(p) if *p != r.display.title => format!("{} · {p}", r.display.title),
            _ => r.display.title.clone(),
        };
        out.push(Notice { title, body });
        if out.len() >= MAX_NOTICES {
            break;
        }
    }
    out
}

/// One notice when ended sessions leave new process trees behind (the moment a
/// session exits with a dev server still running). Same gates as [`notifications`].
#[must_use]
pub fn leftover_notifications(
    prev: &[LeftoverRow],
    next: &[LeftoverRow],
    settings: &AppSettings,
    visible: bool,
) -> Vec<Notice> {
    if !settings.notify_agents || visible {
        return Vec::new();
    }
    let new: Vec<&LeftoverRow> = next
        .iter()
        .filter(|l| l.display.sweepable && !prev.iter().any(|p| p.key == l.key))
        .collect();
    let Some(first) = new.first() else {
        return Vec::new();
    };
    let processes: usize = new.iter().map(|l| l.leftover.footprint.pids.len()).sum();
    let who = if new.iter().all(|l| l.display.agent == first.display.agent) {
        first.display.agent.clone()
    } else {
        "Agent sessions".to_owned()
    };
    let mut ports: Vec<String> = new
        .iter()
        .flat_map(|l| l.display.ports.iter().map(|p| format!(":{p}")))
        .collect();
    ports.dedup();
    let mut body = first.display.command.clone();
    if new.len() > 1 {
        let _ = write!(body, " and {} more", new.len() - 1);
    }
    if !ports.is_empty() {
        let _ = write!(body, " · {}", ports.join(" "));
    }
    vec![Notice {
        title: format!(
            "{who} left {processes} process{} running",
            if processes == 1 { "" } else { "es" }
        ),
        body,
    }]
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use yardmaster_agents::Footprint;
    use yardmaster_core::{Agent, ChildOutcome, ProcessTarget, RefuseReason};

    use super::*;

    fn live(pid: u32, status: LiveStatus, entrypoint: &str) -> LiveSession {
        LiveSession {
            agent: Agent::ClaudeCode,
            pid,
            session_id: Some(format!("s{pid}")),
            title: Some("Fix the build".into()),
            cwd: Some(PathBuf::from("/home/u/web")),
            status,
            status_since_ms: Some(1_000),
            started_at_ms: Some(0),
            entrypoint: Some(entrypoint.into()),
            transcript: None,
            process: ProcessTarget::default(),
            detached: Vec::new(),
            terminal: None,
            worktree: None,
            footprint: Footprint {
                pids: vec![pid, pid + 1],
                memory_bytes: 600 * 1024 * 1024,
                cpu_percent: 12.4,
                ports: vec![5173],
                children: vec!["node".into()],
            },
        }
    }

    #[test]
    fn worktree_and_terminal_are_labelled() {
        let mut s = live(1, LiveStatus::Waiting, "cli");
        s.terminal = Some(yardmaster_agents::Terminal {
            kind: yardmaster_agents::TerminalKind::ITerm,
            label: "iTerm2".into(),
            pid: None,
            session: None,
            tmux_pane: None,
        });
        s.worktree = Some(Worktree {
            path: PathBuf::from("/home/u/web-x"),
            repo: PathBuf::from("/home/u/web"),
            branch: Some("feature/x".into()),
        });
        let d = row(&s, 2_000, None).display;
        assert_eq!(d.host.as_deref(), Some("in iTerm2"));
        assert!(d.can_focus);
        assert_eq!(d.worktree.as_deref(), Some("worktree feature/x"));
        assert_eq!(d.worktree_detail.as_deref(), Some("of web"));
        if let Some(w) = s.worktree.as_mut() {
            w.branch = None;
        }
        let d = row(&s, 2_000, None).display;
        assert_eq!(d.worktree.as_deref(), Some("worktree (detached HEAD)"));
    }

    #[test]
    fn ended_sessions_are_kept_for_the_day() {
        const HOUR: u64 = 3_600_000;
        let a = row(&live(10, LiveStatus::Idle, "cli"), 0, None);
        let b = row(&live(20, LiveStatus::Working, "cli"), 0, None);
        let mut b_cleared = live(20, LiveStatus::Working, "cli");
        b_cleared.session_id = Some("new-id".into());
        let b_cleared = row(&b_cleared, 0, None);
        // Same process with a new session id has not ended; a gone process has.
        let now = 1_000 * HOUR;
        let ended = ended_between(&[a.clone(), b], &[b_cleared], now);
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].key, a.key);
        assert_eq!(ended[0].title, "Fix the build");
        assert!(ended[0].ended.starts_with("Ended "));

        // Newest first; yesterday's drop out; at most ENDED_KEPT.
        let at = |key: &str, ms: u64| EndedRow {
            key: key.into(),
            ended_at_ms: ms,
            ..ended[0].clone()
        };
        let merged = merge_ended(&[at("old", now - 48 * HOUR)], vec![at("x", now)], now);
        assert_eq!(
            merged.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
            ["x"]
        );
        let many: Vec<EndedRow> = (0..20).map(|i| at(&i.to_string(), now - i)).collect();
        let merged = merge_ended(&[], many, now);
        assert_eq!(merged.len(), ENDED_KEPT);
        assert_eq!(merged[0].key, "0");
    }

    #[test]
    fn running_sessions_are_counted_per_usage_agent() {
        let mut gemini_app = live(30, LiveStatus::Waiting, "cli");
        gemini_app.agent = Agent::Antigravity;
        let mut gemini_cli = live(40, LiveStatus::Working, "cli");
        gemini_cli.agent = Agent::GeminiCli;
        let rows: Vec<AgentRow> = [
            live(10, LiveStatus::Idle, "cli"),
            gemini_app,
            live(20, LiveStatus::Waiting, "cli"),
            gemini_cli,
        ]
        .iter()
        .map(|s| row(s, 0, None))
        .collect();
        assert_eq!(
            per_agent(&rows),
            vec![
                AgentRunning {
                    key: "claude-code".into(),
                    running: 2,
                    waiting: 1
                },
                AgentRunning {
                    key: "gemini-cli".into(),
                    running: 2,
                    waiting: 1
                },
            ]
        );
        assert!(per_agent(&[]).is_empty());
        let p = scan_payload(vec![live(10, LiveStatus::Idle, "cli")], Vec::new());
        assert_eq!(p.per_agent.len(), 1);
    }

    fn scan_payload(sessions: Vec<LiveSession>, leftovers: Vec<Leftover>) -> AgentsPayload {
        payload(
            &LiveScan {
                sessions,
                leftovers,
                taken_at_ms: 2_000,
            },
            Some(Path::new("/home/u")),
        )
    }

    fn leftover(pid: u32, reason: LeftoverReason, protected: Option<&str>) -> Leftover {
        Leftover {
            agent: Agent::ClaudeCode,
            session_id: Some("aaaabbbb".into()),
            reason,
            process: ProcessTarget {
                pid,
                name: "node".into(),
                exe: None,
                started_at: Some(77),
                same_user: true,
            },
            command: "node server.js".into(),
            cwd: Some(PathBuf::from("/home/u/web")),
            footprint: Footprint {
                pids: vec![pid, pid + 1],
                memory_bytes: 48 * 1024 * 1024,
                cpu_percent: 0.0,
                ports: vec![3000],
                children: Vec::new(),
            },
            protected: protected.map(str::to_owned),
        }
    }

    fn rows(sessions: Vec<LiveSession>, now_ms: u64) -> Vec<AgentRow> {
        payload(
            &LiveScan {
                sessions,
                leftovers: Vec::new(),
                taken_at_ms: now_ms,
            },
            Some(Path::new("/home/u")),
        )
        .rows
    }

    #[test]
    fn rows_put_active_sessions_first_then_newest() {
        let mut idle_new = live(1, LiveStatus::Idle, "cli");
        idle_new.status_since_ms = Some(9_000);
        let mut idle_old = live(2, LiveStatus::Idle, "cli");
        idle_old.status_since_ms = Some(2_000);
        let mut working_old = live(3, LiveStatus::Working, "cli");
        working_old.status_since_ms = Some(1_000);
        let mut waiting_new = live(4, LiveStatus::Waiting, "cli");
        waiting_new.status_since_ms = Some(5_000);
        let mut tie_a = live(5, LiveStatus::Idle, "cli");
        tie_a.status_since_ms = Some(2_000);
        let r = rows(
            vec![idle_old, idle_new, working_old, waiting_new, tie_a],
            10_000,
        );
        let pids: Vec<&str> = r.iter().map(|x| x.key.as_str()).collect();
        assert_eq!(pids, ["4:s4", "3:s3", "1:s1", "2:s2", "5:s5"]);
    }

    #[test]
    fn labels() {
        let p = payload(
            &LiveScan {
                sessions: vec![
                    live(10, LiveStatus::Waiting, "cli"),
                    live(20, LiveStatus::Working, "cli"),
                ],
                leftovers: Vec::new(),
                taken_at_ms: 1_000 + 4 * 60_000,
            },
            Some(Path::new("/home/u")),
        );
        assert_eq!(p.summary, "2 agents · 1 waiting");
        let d = &p.rows[0].display;
        assert_eq!(d.status_label, "Waiting for you");
        assert_eq!(d.since.as_deref(), Some("for 4 minutes"));
        assert_eq!(d.host.as_deref(), Some("in a terminal"));
        assert_eq!(d.meta, "2 processes · 600 MB · 12% CPU");
        assert_eq!(d.project.as_deref(), Some("web"));
        assert_eq!(p.rows[0].key, "10:s10");
        assert_eq!(summary(0, 0), "");
    }

    #[test]
    fn notifies_on_finish_and_on_waiting_but_not_for_desktop_sessions() {
        let settings = AppSettings::default();
        let prev = rows(
            vec![
                live(10, LiveStatus::Working, "cli"),
                live(20, LiveStatus::Working, "cli"),
                live(30, LiveStatus::Working, "claude-desktop"),
            ],
            5_000,
        );
        let next = rows(
            vec![
                live(10, LiveStatus::Idle, "cli"),
                live(20, LiveStatus::Waiting, "cli"),
                live(30, LiveStatus::Idle, "claude-desktop"),
                live(40, LiveStatus::Waiting, "cli"), // new: not a transition
            ],
            6_000,
        );
        let n = notifications(&prev, &next, &settings, false);
        let titles: Vec<&str> = n.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["Claude Code needs you", "Claude Code finished"]
        );
        assert_eq!(n[0].body, "Fix the build · web");
        let got = notifications(&prev, &next, &settings, true);
        assert!(got.is_empty(), "{got:?}");
        let off = AppSettings {
            notify_agents: false,
            ..AppSettings::default()
        };
        let got = notifications(&prev, &next, &off, false);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn signature_ignores_small_cpu_and_memory_noise() {
        let a = scan_payload(vec![live(10, LiveStatus::Working, "cli")], Vec::new());
        let mut jitter = live(10, LiveStatus::Working, "cli");
        jitter.footprint.cpu_percent = 13.9;
        jitter.footprint.memory_bytes += 1024 * 1024;
        let b = scan_payload(vec![jitter], Vec::new());
        assert_eq!(signature(&a), signature(&b));
        let c = scan_payload(vec![live(10, LiveStatus::Idle, "cli")], Vec::new());
        assert_ne!(signature(&a), signature(&c));
        let d = scan_payload(
            vec![live(10, LiveStatus::Working, "cli")],
            vec![leftover(50, LeftoverReason::SessionEnded, None)],
        );
        assert_ne!(signature(&a), signature(&d));
    }

    #[test]
    fn leftover_labels_and_counts() {
        let p = scan_payload(
            vec![live(10, LiveStatus::Idle, "claude-desktop")],
            vec![
                leftover(50, LeftoverReason::SessionEnded, None),
                leftover(60, LeftoverReason::SessionUnknown, None),
                leftover(70, LeftoverReason::SessionEnded, Some("postgres")),
            ],
        );
        assert!(!p.rows[0].display.can_end);
        assert_eq!(p.sweepable, 1);
        assert_eq!(p.leftover_summary, "3 left behind · 144 MB");
        let [ended, unclear, kept] = &p.leftovers[..] else {
            panic!("three rows");
        };
        assert_eq!(ended.key, "50:77");
        assert_eq!(ended.display.state, "Session ended");
        assert_eq!(ended.display.meta, "2 processes · 48 MB");
        assert_eq!(ended.display.folder.as_deref(), Some("~/web"));
        assert!(ended
            .display
            .explain
            .contains("Claude Code session aaaabbbb"));
        assert!(unclear.display.stoppable && !unclear.display.sweepable);
        assert_eq!(kept.display.state, "Protected (postgres)");
        assert!(!kept.display.stoppable);
    }

    #[test]
    fn notifies_once_for_new_sweepable_leftovers() {
        let settings = AppSettings::default();
        let before = scan_payload(
            Vec::new(),
            vec![leftover(50, LeftoverReason::SessionEnded, None)],
        );
        let after = scan_payload(
            Vec::new(),
            vec![
                leftover(50, LeftoverReason::SessionEnded, None),
                leftover(60, LeftoverReason::SessionEnded, None),
                leftover(70, LeftoverReason::SessionUnknown, None),
            ],
        );
        let n = leftover_notifications(&before.leftovers, &after.leftovers, &settings, false);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].title, "Claude Code left 2 processes running");
        assert_eq!(n[0].body, "node server.js · :3000");
        let got = leftover_notifications(&after.leftovers, &after.leftovers, &settings, false);
        assert!(got.is_empty(), "{got:?}");
        let got = leftover_notifications(&before.leftovers, &after.leftovers, &settings, true);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn stop_summary_lines() {
        let report = |outcome: KillOutcome, child: KillOutcome| StopReport {
            pid: 1,
            process_name: "node".into(),
            outcome,
            children: vec![ChildOutcome {
                pid: 2,
                name: "esbuild".into(),
                outcome: child,
            }],
            elapsed_ms: 20,
        };
        let done = stop_summary(&[report(KillOutcome::Terminated, KillOutcome::Terminated)]);
        assert_eq!(done.message, "Stopped 2 processes in 20 ms");
        assert!(!done.can_force);
        let stuck = stop_summary(&[report(KillOutcome::Terminated, KillOutcome::StillRunning)]);
        assert_eq!(stuck.result, "still_running");
        assert_eq!(stuck.message, "1 process still running after SIGTERM");
        assert!(stuck.can_force);
        let refused = stop_summary(&[report(
            KillOutcome::Refused {
                reason: RefuseReason::OwnProcess,
            },
            KillOutcome::AlreadyGone,
        )]);
        assert_eq!(refused.result, "refused");
    }
}
