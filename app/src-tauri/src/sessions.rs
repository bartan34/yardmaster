//! Agent sessions for the main window's History and Reclaim views.
//!
//! Like `view` for ports, every label the WebView shows is computed here from
//! `yardmaster-agents`; the frontend only filters and renders. Read-only: nothing in this
//! module deletes or moves files (Reclaim goes through `prune_safely` in `reclaim`).

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;
use yardmaster_agents::{resume_command, Scan, Session};

use crate::view::human_age;

/// Label for sessions without a recorded working directory.
const NO_FOLDER: &str = "No folder recorded";

/// How many project groups the Reclaim view lists before folding the rest.
const TOP_PROJECTS: usize = 12;

/// Everything the History and Reclaim views need, from one scan.
#[derive(Debug, Clone, Serialize)]
pub struct SessionsPayload {
    /// When the scan finished, milliseconds since the Unix epoch.
    pub scanned_at_ms: u64,
    /// How long the scan took.
    pub duration_ms: u64,
    /// Sessions, newest first.
    pub rows: Vec<SessionRow>,
    /// Disk use grouped by agent and by project.
    pub storage: Storage,
    /// Problems from the scan (unreadable files, skipped lines).
    pub notes: Vec<String>,
}

/// One session plus its display labels.
#[derive(Debug, Clone, Serialize)]
pub struct SessionRow {
    /// Stable key: `agent:id`.
    pub key: String,
    /// Labels for the list.
    pub display: SessionDisplay,
    /// The raw session as read from disk.
    pub session: Session,
}

/// Labels for one session row.
#[derive(Debug, Clone, Serialize)]
pub struct SessionDisplay {
    /// `Claude Code`, `Codex`.
    pub agent: String,
    /// The vendor's title, else the first prompt, else `Untitled`.
    pub title: String,
    /// True when `title` is the first prompt rather than a recorded title.
    pub from_prompt: bool,
    /// True when `title` is the `Untitled` fallback.
    pub untitled: bool,
    /// The first thing the user asked, on one line (shown in the detail row).
    pub prompt: Option<String>,
    /// Last path component of the working directory.
    pub project: String,
    /// Full working directory, home shortened to `~`.
    pub folder: Option<String>,
    /// `3 hours ago`, at scan time.
    pub active: Option<String>,
    /// `29.1 MB`.
    pub size: String,
    /// `149.2M`.
    pub tokens: String,
    /// Models, comma separated.
    pub models: String,
    /// Short tags: `+15 subagents`, `subagent`, `archived`.
    pub tags: Vec<String>,
    /// `cd <folder> && claude --resume <id>`; none for subagents.
    pub resume: Option<String>,
}

/// Disk use summary.
#[derive(Debug, Clone, Serialize)]
pub struct Storage {
    /// Bytes across all sessions.
    pub total_bytes: u64,
    /// `653.3 MB`.
    pub total: String,
    /// Number of sessions.
    pub sessions: usize,
    /// One group per agent, largest first.
    pub by_agent: Vec<StorageGroup>,
    /// Largest projects first; the tail beyond the top few is folded into one group.
    pub by_project: Vec<StorageGroup>,
}

/// Bytes and session count for one agent or project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StorageGroup {
    /// `Codex`, `yardmaster`, `12 other projects`.
    pub label: String,
    /// Folder or agent list, for a second line.
    pub detail: Option<String>,
    /// Bytes on disk.
    pub bytes: u64,
    /// `434.2 MB`.
    pub size: String,
    /// Sessions in the group.
    pub sessions: usize,
    /// Share of the total, 0–100, rounded.
    pub percent: u8,
}

/// Build the payload from a scan.
#[must_use]
pub fn payload(
    scan: Scan,
    scanned_at_ms: u64,
    duration_ms: u64,
    home: Option<&Path>,
) -> SessionsPayload {
    let now_s = scanned_at_ms / 1000;
    let storage = storage(&scan.sessions, home);
    let rows = scan
        .sessions
        .into_iter()
        .map(|s| row(s, now_s, home))
        .collect();
    SessionsPayload {
        scanned_at_ms,
        duration_ms,
        rows,
        storage,
        notes: scan.notes,
    }
}

fn row(session: Session, now_s: u64, home: Option<&Path>) -> SessionRow {
    let title = session
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned);
    let mut tags = Vec::new();
    if session.subagents > 0 {
        tags.push(format!(
            "+{} subagent{}",
            session.subagents,
            if session.subagents == 1 { "" } else { "s" }
        ));
    }
    if session.subagent {
        tags.push("subagent".to_owned());
    }
    if session.archived {
        tags.push("archived".to_owned());
    }
    let prompt = session
        .first_prompt
        .as_deref()
        .map(yardmaster_core::redact::strip_control);
    let from_prompt = title.is_none() && prompt.is_some();
    let display = SessionDisplay {
        agent: session.agent.label(),
        untitled: title.is_none() && prompt.is_none(),
        from_prompt,
        title: title
            .or_else(|| prompt.clone())
            .unwrap_or_else(|| "Untitled".to_owned()),
        prompt,
        project: project_label(session.cwd.as_deref()),
        folder: session.cwd.as_deref().map(|c| tilde(c, home)),
        active: session.modified_ms.map(|ms| human_age(now_s, ms / 1000)),
        size: size_label(session.bytes),
        tokens: count_label(session.tokens.total()),
        models: session.models.join(", "),
        tags,
        resume: resume_command(&session),
    };
    SessionRow {
        key: key(&session),
        display,
        session,
    }
}

/// Stable row key: `agent:id`.
pub(crate) fn key(session: &Session) -> String {
    format!("{}:{}", agent_slug(&session.agent), session.id)
}

/// The agent's serde id (`claude-code`, `codex`, `gemini-cli`, …), falling back to its
/// display label if serialization ever fails.
pub(crate) fn agent_slug(agent: &yardmaster_core::Agent) -> String {
    serde_json::to_value(agent)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| agent.label())
}

/// Group sessions by agent and by project folder.
#[must_use]
pub fn storage(sessions: &[Session], home: Option<&Path>) -> Storage {
    let total_bytes = sessions
        .iter()
        .fold(0u64, |acc, s| acc.saturating_add(s.bytes));

    let mut agents: Vec<(String, u64, usize)> = Vec::new();
    for s in sessions {
        let label = s.agent.label();
        match agents.iter_mut().find(|(l, _, _)| *l == label) {
            Some((_, bytes, n)) => {
                *bytes = bytes.saturating_add(s.bytes);
                *n += 1;
            }
            None => agents.push((label, s.bytes, 1)),
        }
    }
    let mut by_agent: Vec<StorageGroup> = agents
        .into_iter()
        .map(|(label, bytes, n)| group(label, None, bytes, n, total_bytes))
        .collect();
    sort_groups(&mut by_agent);

    // Keyed by folder (or None); the value collects bytes, count, and agent labels.
    let mut projects: HashMap<Option<&Path>, (u64, usize, Vec<String>)> = HashMap::new();
    for s in sessions {
        let slot = projects.entry(s.cwd.as_deref()).or_default();
        slot.0 = slot.0.saturating_add(s.bytes);
        slot.1 += 1;
        let agent = s.agent.label();
        if !slot.2.contains(&agent) {
            slot.2.push(agent);
        }
    }
    let mut by_project: Vec<StorageGroup> = projects
        .into_iter()
        .map(|(cwd, (bytes, n, mut agents))| {
            agents.sort();
            let folder = cwd.map(|c| tilde(c, home));
            let detail = match folder {
                Some(f) => format!("{f} · {}", agents.join(", ")),
                None => agents.join(", "),
            };
            group(project_label(cwd), Some(detail), bytes, n, total_bytes)
        })
        .collect();
    sort_groups(&mut by_project);
    if by_project.len() > TOP_PROJECTS + 1 {
        let rest = by_project.split_off(TOP_PROJECTS);
        let bytes = rest.iter().fold(0u64, |acc, g| acc.saturating_add(g.bytes));
        let n = rest.iter().map(|g| g.sessions).sum();
        by_project.push(group(
            format!("{} other projects", rest.len()),
            None,
            bytes,
            n,
            total_bytes,
        ));
    }

    Storage {
        total_bytes,
        total: size_label(total_bytes),
        sessions: sessions.len(),
        by_agent,
        by_project,
    }
}

fn group(
    label: String,
    detail: Option<String>,
    bytes: u64,
    sessions: usize,
    total: u64,
) -> StorageGroup {
    StorageGroup {
        label,
        detail,
        bytes,
        size: size_label(bytes),
        sessions,
        percent: percent(bytes, total),
    }
}

fn sort_groups(groups: &mut [StorageGroup]) {
    groups.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.label.cmp(&b.label)));
}

pub(crate) fn percent(part: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    let p = (u128::from(part) * 100 + u128::from(total) / 2) / u128::from(total);
    u8::try_from(p.min(100)).unwrap_or(100)
}

pub(crate) fn project_label(cwd: Option<&Path>) -> String {
    cwd.and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .or_else(|| cwd.map(|c| c.display().to_string()))
        .unwrap_or_else(|| NO_FOLDER.to_owned())
}

/// `path` with the home folder shown as `~`, written `~/a/b` on every OS like the CLI
/// (on Windows the `\` after the home folder become `/`). Display only.
pub(crate) fn tilde(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => {
            let rest = rest.display().to_string();
            let rest = if cfg!(windows) {
                rest.replace('\\', "/")
            } else {
                rest
            };
            format!("~/{rest}")
        }
        None => path.display().to_string(),
    }
}

#[allow(clippy::cast_precision_loss)] // display only
pub(crate) fn size_label(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[allow(clippy::cast_precision_loss)] // display only
pub(crate) fn count_label(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}k", n as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.1}B", n as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use yardmaster_core::Agent;

    use super::*;

    fn session(agent: Agent, id: &str, cwd: Option<&str>, bytes: u64) -> Session {
        let mut s = Session::new(agent, id.into(), PathBuf::from(id));
        s.cwd = cwd.map(PathBuf::from);
        s.bytes = bytes;
        s
    }

    #[test]
    fn groups_by_agent_and_project_largest_first() {
        let sessions = vec![
            session(Agent::ClaudeCode, "a", Some("/home/u/web"), 100),
            session(Agent::Codex, "b", Some("/home/u/web"), 300),
            session(Agent::Codex, "c", Some("/home/u/api"), 50),
            session(Agent::Codex, "d", None, 50),
        ];
        let s = storage(&sessions, Some(Path::new("/home/u")));
        assert_eq!(s.total_bytes, 500);
        assert_eq!(s.sessions, 4);
        assert_eq!(s.by_agent[0].label, "Codex");
        assert_eq!(s.by_agent[0].bytes, 400);
        assert_eq!(s.by_agent[0].percent, 80);
        assert_eq!(s.by_project[0].label, "web");
        assert_eq!(s.by_project[0].sessions, 2);
        assert_eq!(
            s.by_project[0].detail.as_deref(),
            Some("~/web · Claude Code, Codex")
        );
        assert!(s.by_project.iter().any(|g| g.label == NO_FOLDER));
    }

    #[test]
    fn long_project_tails_fold_into_one_group() {
        let sessions: Vec<Session> = (0..20)
            .map(|i| {
                session(
                    Agent::Codex,
                    &format!("s{i}"),
                    Some(&format!("/p/{i}")),
                    10 + i,
                )
            })
            .collect();
        let s = storage(&sessions, None);
        assert_eq!(s.by_project.len(), TOP_PROJECTS + 1);
        let last = s.by_project.last().unwrap();
        assert_eq!(last.label, "8 other projects");
        assert_eq!(last.sessions, 8);
    }

    #[test]
    fn row_labels() {
        let mut s = session(
            Agent::ClaudeCode,
            "id1",
            Some("/home/u/yardmaster"),
            30 * 1024 * 1024,
        );
        s.subagents = 2;
        s.archived = true;
        s.title = Some("  ".into());
        s.modified_ms = Some(1_000_000);
        s.tokens.output = 1_500_000;
        let r = row(s, 1000 + 3 * 3600, Some(Path::new("/home/u")));
        assert_eq!(r.key, "claude-code:id1");
        assert_eq!(r.display.title, "Untitled");
        assert!(r.display.untitled);
        assert!(!r.display.from_prompt);
        assert_eq!(r.display.project, "yardmaster");
        assert_eq!(r.display.size, "30.0 MB");
        assert_eq!(r.display.tokens, "1.5M");
        assert_eq!(r.display.active.as_deref(), Some("3 hours ago"));
        assert_eq!(r.display.tags, vec!["+2 subagents", "archived"]);
        assert_eq!(
            r.display.resume.as_deref(),
            Some("cd /home/u/yardmaster && claude --resume id1")
        );
        let mut s2 = session(Agent::Codex, "id2", None, 0);
        s2.first_prompt = Some("fix the build".into());
        let r2 = row(s2, 0, None);
        assert_eq!(r2.display.title, "fix the build");
        assert!(r2.display.from_prompt && !r2.display.untitled);
        assert_eq!(r2.display.resume.as_deref(), Some("codex resume id2"));
        let mut sub = session(Agent::Codex, "x", None, 0);
        sub.subagent = true;
        assert_eq!(row(sub, 0, None).display.resume, None);
    }

    #[test]
    fn percent_rounds_and_handles_zero() {
        assert_eq!(percent(1, 3), 33);
        assert_eq!(percent(2, 3), 67);
        assert_eq!(percent(5, 0), 0);
    }
}
