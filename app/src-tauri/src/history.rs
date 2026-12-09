//! Full-text search and Markdown export for the History view, and its Prompts,
//! Commands, and Files lists.
//!
//! The last `list_sessions` scan is kept in [`SessionCache`] so a search or an export
//! works on exactly the sessions the window shows, keyed like its rows. Snippets are
//! redacted here, before they reach the WebView. Exports are written to the Downloads
//! folder with a fresh name: an existing file is never overwritten.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use yardmaster_agents::activity::{
    command_report, file_report, read_many, select, ActivityOptions, FileSummary, SessionActivity,
};
use yardmaster_agents::export::ExportOptions;
use yardmaster_agents::hygiene::ActionKind;
use yardmaster_agents::prompts::{
    prompts, PromptCoverage, PromptOptions, PromptRoots, PromptSource,
};
use yardmaster_agents::usage::local_format;
use yardmaster_agents::{SearchOptions, Session, Snippet, Speaker};
use yardmaster_core::redact::{redact_text, strip_control};
use yardmaster_core::Agent;

use crate::sessions::{self, agent_slug, project_label, size_label, tilde};
use crate::util::{blocking, SessionDerivedCache};
use crate::view::human_age;

type EvictHook = Box<dyn Fn(&HashSet<String>) + Send + Sync>;

/// Sessions from the latest scan, shared by search and export.
#[derive(Default)]
pub struct SessionCache {
    sessions: Mutex<Option<Arc<Vec<Session>>>>,
    evict_hooks: Mutex<Vec<EvictHook>>,
    /// Bumped by [`Self::invalidate`] (under the `sessions` lock), so a scan that started
    /// before a prune or restore cannot put the deleted sessions back in the cache.
    generation: AtomicU64,
}

impl SessionCache {
    /// Register a hook run with the live session keys whenever [`Self::store`] updates the
    /// cache, so derived caches evict deleted sessions.
    pub fn on_store(&self, hook: impl Fn(&HashSet<String>) + Send + Sync + 'static) {
        self.evict_hooks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Box::new(hook));
    }

    /// Replace the cached sessions and evict deleted keys from any registered derived
    /// caches.
    pub fn store(&self, sessions: Vec<Session>) {
        self.publish(None, Arc::new(sessions));
    }

    /// The current generation; pass it to [`Self::store_from`] with a scan started after
    /// reading it.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// [`Self::store`] a scan started at `generation`, unless the cache was invalidated
    /// since (the scan may then hold sessions that were just moved away). True when stored.
    pub fn store_from(&self, generation: u64, sessions: Vec<Session>) -> bool {
        self.publish(Some(generation), Arc::new(sessions))
    }

    fn publish(&self, generation: Option<u64>, sessions: Arc<Vec<Session>>) -> bool {
        let live: Option<HashSet<String>> = {
            let hooks = self
                .evict_hooks
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            (!hooks.is_empty()).then(|| sessions.iter().map(sessions::key).collect())
        };
        {
            let mut slot = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
            if generation.is_some_and(|g| g != self.generation()) {
                return false;
            }
            *slot = Some(sessions);
        }
        if let Some(live) = live {
            let hooks = self
                .evict_hooks
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for hook in hooks.iter() {
                hook(&live);
            }
        }
        true
    }

    /// Drop the cached sessions so the next [`Self::get`] rescans from disk.
    pub fn invalidate(&self) {
        let mut slot = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        *slot = None;
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// The cached sessions; scans once when nothing is cached yet (an empty machine stays
    /// cached as `Some([])` rather than rescanning on every call).
    pub fn get(&self) -> Arc<Vec<Session>> {
        if let Some(cached) = self
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(Arc::clone)
        {
            return cached;
        }
        // The scanned `Arc` is returned, not looked up again (an `invalidate()` right after
        // the store would hand back an empty vector). A scan overtaken by an `invalidate()`
        // is not cached and is taken again, a few times at most.
        let mut attempts = 0;
        loop {
            let generation = self.generation();
            let scanned = Arc::new(yardmaster_agents::scan_all().sessions);
            attempts += 1;
            if self.publish(Some(generation), Arc::clone(&scanned)) || attempts == 3 {
                return scanned;
            }
        }
    }
}

/// Snippets shown under each matching row.
const SNIPPETS_PER_SESSION: usize = 2;

/// Lead-in kept before a match, so the match stays inside the narrow row.
const LEAD_CHARS: usize = 28;

/// Result of a content search, keyed like the History rows.
#[derive(Debug, Clone, Serialize)]
pub struct SearchPayload {
    /// The query as searched.
    pub query: String,
    /// Matching sessions, newest first.
    pub hits: Vec<SearchRow>,
    /// `Searched 484.6 MB in 0.12 s`.
    pub summary: String,
}

/// One matching session.
#[derive(Debug, Clone, Serialize)]
pub struct SearchRow {
    /// Row key (`agent:id`).
    pub key: String,
    /// `3 matches`.
    pub matches: String,
    /// The first few matches, redacted.
    pub snippets: Vec<SnippetLine>,
}

/// One match with a little context.
#[derive(Debug, Clone, Serialize)]
pub struct SnippetLine {
    /// `You`, `Claude Code`.
    pub who: String,
    /// Text before the match.
    pub before: String,
    /// The matched text, as written.
    pub matched: String,
    /// Text after the match.
    pub after: String,
}

/// Search prompts and replies of every cached session.
#[must_use]
pub fn search(sessions: &[Session], query: &str) -> SearchPayload {
    let started = std::time::Instant::now();
    let result = yardmaster_agents::search(
        sessions,
        query,
        SearchOptions {
            limit: 0,
            snippets: SNIPPETS_PER_SESSION,
        },
    );
    let elapsed = started.elapsed().as_secs_f64();
    let hits = result
        .hits
        .iter()
        .map(|hit| {
            let session = &sessions[hit.index];
            SearchRow {
                key: sessions::key(session),
                matches: match hit.matches {
                    1 => "1 match".to_owned(),
                    n => format!("{n} matches"),
                },
                snippets: hit
                    .snippets
                    .iter()
                    .map(|s| snippet_line(session, s))
                    .collect(),
            }
        })
        .collect();
    let mut summary = format!("Searched {} in {elapsed:.2} s", size_label(result.bytes));
    if result.unreadable > 0 {
        let _ = write!(summary, " · {} unreadable", result.unreadable);
    }
    SearchPayload {
        query: query.to_owned(),
        hits,
        summary,
    }
}

fn snippet_line(session: &Session, s: &Snippet) -> SnippetLine {
    let clean = |text: &str| strip_control(&redact_text(text));
    SnippetLine {
        who: match s.speaker {
            Speaker::User => "You".to_owned(),
            Speaker::Assistant => session.agent.label(),
        },
        before: lead_in(&clean(&s.before)),
        matched: clean(&s.matched),
        after: clean(&s.after),
    }
}

/// The last [`LEAD_CHARS`] of `before`, starting at a word when one starts nearby.
fn lead_in(before: &str) -> String {
    let body = before.strip_prefix('…').unwrap_or(before);
    let count = body.chars().count();
    if count <= LEAD_CHARS {
        return before.to_owned();
    }
    let tail: String = body.chars().skip(count - LEAD_CHARS).collect();
    let tail = match tail
        .char_indices()
        .take(10)
        .find(|(_, c)| c.is_whitespace())
    {
        Some((i, _)) => tail[i..].trim_start().to_owned(),
        None => tail,
    };
    format!("…{tail}")
}

/// Where an export went.
#[derive(Debug, Clone, Serialize)]
pub struct ExportResult {
    /// Full path of the written file.
    pub path: String,
    /// `Saved claude-code-yardmaster-1a2b3c4d.md to Downloads`.
    pub message: String,
}

/// Render `session` as Markdown and write it into `dir` under a fresh name.
///
/// # Errors
///
/// Returns a message when the transcript cannot be read or no file can be created.
pub fn export(session: &Session, redact: bool, dir: &Path) -> Result<PathBuf, String> {
    let text = yardmaster_agents::session_markdown(session, ExportOptions { redact })
        .map_err(|e| e.to_string())?;
    let stem = file_stem(session);
    for n in 1..=99 {
        let name = if n == 1 {
            format!("{stem}.md")
        } else {
            format!("{stem}-{n}.md")
        };
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(text.as_bytes())
                    .map_err(|e| format!("could not write {}: {e}", path.display()))?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("could not create {}: {e}", path.display())),
        }
    }
    Err(format!(
        "{} already holds 99 exports of this session",
        dir.display()
    ))
}

/// `claude-code-yardmaster-1a2b3c4d`: agent, project, and the start of the id, reduced to
/// characters every file system accepts.
fn file_stem(session: &Session) -> String {
    let project = session
        .cwd
        .as_deref()
        .map(|c| project_label(Some(c)))
        .unwrap_or_default();
    let id: String = session.id.chars().take(8).collect();
    let raw = format!("{}-{project}-{id}", session.agent.label());
    let mut out = String::new();
    for c in raw.chars() {
        if c.is_alphanumeric() || c == '.' || c == '_' {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches(['-', '.']).to_owned();
    if out.is_empty() {
        "session".to_owned()
    } else {
        out
    }
}

// --- Prompts, Commands, and Files views ----------------------------------------------
//
// Read-only lists across sessions: what the user typed (`yardmaster_agents::prompts`),
// the shell commands agents ran and the files they changed (`yardmaster_agents::
// activity`). Text arrives masked from the agents crate; this block adds labels and
// keys rows like the Sessions list so a click opens the session. Per-session activity
// is cached by key, modification time, and size, so switching filters re-reads only
// sessions that changed.

/// Most prompt and command rows sent to the WebView; the summary says when more matched.
const MAX_ROWS: usize = 500;

/// Most files sent per project.
const MAX_FILES_PER_PROJECT: usize = 200;

/// What the Prompts, Commands, and Files views ask for.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ActivityRequest {
    /// Days to cover, up to now; 0 covers everything.
    #[serde(default)]
    pub days: u32,
    /// Only this agent.
    #[serde(default)]
    pub agent: Option<Agent>,
    /// Only this folder or below it (a `folder` value from [`Facet`]).
    #[serde(default)]
    pub project: Option<String>,
    /// Only text (or paths) containing this, case-insensitively.
    #[serde(default)]
    pub query: Option<String>,
    /// Commands only: only those with a risk flag.
    #[serde(default)]
    pub risky_only: bool,
}

/// One choice in an agent or project filter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Facet {
    /// Agent serde id or full folder path, sent back in [`ActivityRequest`].
    pub value: String,
    /// `Claude Code`, `shop`.
    pub label: String,
    /// The folder with `~`, for a tooltip; `None` for agents.
    pub detail: Option<String>,
}

/// Result of `list_prompts`.
#[derive(Debug, Clone, Serialize)]
pub struct PromptsPayload {
    /// Newest first, at most [`MAX_ROWS`].
    pub rows: Vec<PromptRow>,
    /// `798 prompts in the last 30 days · newest 500 shown`.
    pub summary: String,
    /// Agents with prompts, for the agent filter.
    pub agents: Vec<Facet>,
    /// Folders with prompts in the time range, most first.
    pub projects: Vec<Facet>,
    /// `Cursor and OpenCode keep no prompt history: …`, unreadable files.
    pub notes: Vec<String>,
}

/// One prompt.
#[derive(Debug, Clone, Serialize)]
pub struct PromptRow {
    /// Unique within the payload.
    pub id: String,
    /// Agent serde id, for the vendor dot.
    pub agent: Agent,
    /// `Claude Code`.
    pub agent_label: String,
    /// The prompt, secrets masked.
    pub text: String,
    /// `Mon 9 Nov 14:02`, empty when not recorded.
    pub when: String,
    /// `2 hours ago`, empty when not recorded.
    pub age: String,
    /// `shop`, or `(no folder)`.
    pub project: String,
    /// `~/code/shop`.
    pub folder: Option<String>,
    /// The session it started or belongs to (`agent:id`), when it is still listed.
    pub session_key: Option<String>,
    /// Only the session's first prompt is known (the agent keeps no prompt history).
    pub first_only: bool,
}

/// Result of `list_commands`.
#[derive(Debug, Clone, Serialize)]
pub struct CommandsPayload {
    /// Newest first, at most [`MAX_ROWS`].
    pub rows: Vec<CommandRowView>,
    /// `838 commands from 24 sessions · 150 flagged`.
    pub summary: String,
    /// `Read 25 sessions in 0.4 s`.
    pub detail: String,
    /// Agents with sessions in the time range.
    pub agents: Vec<Facet>,
    /// Folders with sessions in the time range.
    pub projects: Vec<Facet>,
    /// `Cursor records no time per command: …`, unreadable transcripts.
    pub notes: Vec<String>,
}

/// One command.
#[derive(Debug, Clone, Serialize)]
pub struct CommandRowView {
    /// Unique within the payload.
    pub id: String,
    /// Agent serde id, for the vendor dot.
    pub agent: Agent,
    /// `Claude Code`.
    pub agent_label: String,
    /// The command, secrets masked.
    pub text: String,
    /// `Bash`, `shell`.
    pub tool: String,
    /// `Mon 9 Nov 14:02`; for an untimed command, the session's day.
    pub when: String,
    /// `2 hours ago`.
    pub age: String,
    /// The time is the call's own.
    pub timed: bool,
    /// `shop`.
    pub project: String,
    /// `~/code/shop`.
    pub folder: Option<String>,
    /// The session (`agent:id`).
    pub session_key: String,
    /// `deletes recursively`, `runs as root`.
    pub risks: Vec<String>,
}

/// Result of `list_files`.
#[derive(Debug, Clone, Serialize)]
pub struct FilesPayload {
    /// Projects, most recently changed first.
    pub projects: Vec<ProjectFilesView>,
    /// `136 files in 12 projects · 395 changes`.
    pub summary: String,
    /// `Read 25 sessions in 0.4 s`.
    pub detail: String,
    /// Agents with sessions in the time range.
    pub agents: Vec<Facet>,
    /// Folders with sessions in the time range.
    pub projects_filter: Vec<Facet>,
    /// Untimed agents, unreadable transcripts.
    pub notes: Vec<String>,
}

/// The files changed in one project.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectFilesView {
    /// Unique within the payload.
    pub id: String,
    /// `shop`.
    pub project: String,
    /// `~/code/shop`.
    pub folder: Option<String>,
    /// `12 files · 2 hours ago`.
    pub summary: String,
    /// Most recently changed first.
    pub files: Vec<FileRowView>,
}

/// One file.
#[derive(Debug, Clone, Serialize)]
pub struct FileRowView {
    /// Unique within the payload.
    pub id: String,
    /// `src/cart.ts`, or `~/notes.md` outside the project.
    pub path: String,
    /// The full path, for a tooltip.
    pub full: String,
    /// `edited`, `written`, `written, edited`.
    pub kinds: String,
    /// `3 changes`.
    pub changes: String,
    /// Agents that changed it, in order of first change.
    pub agents: Vec<Agent>,
    /// `Claude Code, Codex`.
    pub agent_labels: String,
    /// `Mon 9 Nov 14:02` of the latest change.
    pub when: String,
    /// `2 hours ago`.
    pub age: String,
    /// The session of the latest change (`agent:id`).
    pub session_key: String,
}

/// Per-session activity, keyed by row key; reused while the session's file is unchanged.
pub type ActivityCache = SessionDerivedCache<SessionActivity>;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn since(days: u32, now_ms: u64) -> Option<u64> {
    (days > 0).then(|| now_ms.saturating_sub(u64::from(days) * 86_400_000))
}

fn range_label(days: u32) -> String {
    match days {
        0 => "on disk".to_owned(),
        1 => "in the last day".to_owned(),
        n => format!("in the last {n} days"),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn when_label(at_ms: Option<u64>, timed: bool) -> String {
    match at_ms {
        Some(ms) if timed => local_format(ms, "%a %-d %b %H:%M"),
        Some(ms) => local_format(ms, "%a %-d %b"),
        None => String::new(),
    }
}

fn age_label(at_ms: Option<u64>, now_ms: u64) -> String {
    at_ms.map_or_else(String::new, |ms| human_age(now_ms / 1000, ms / 1000))
}

fn agent_facet(agent: &Agent) -> Facet {
    Facet {
        value: agent_slug(agent),
        label: agent.label(),
        detail: None,
    }
}

fn project_facet(dir: &Path, home: Option<&Path>) -> Facet {
    Facet {
        value: dir.to_string_lossy().into_owned(),
        label: project_label(Some(dir)),
        detail: Some(tilde(dir, home)),
    }
}

/// Agents (vendor order) and folders (most sessions first) of sessions active in the
/// range, before the agent and project filters.
fn session_facets(
    sessions: &[Session],
    since_ms: Option<u64>,
    home: Option<&Path>,
) -> (Vec<Facet>, Vec<Facet>) {
    let in_range = select(
        sessions,
        &ActivityOptions {
            since_ms,
            ..ActivityOptions::default()
        },
    );
    let mut agents: Vec<Agent> = Vec::new();
    let mut folders: HashMap<&Path, usize> = HashMap::new();
    for &i in &in_range {
        let s = &sessions[i];
        if !agents.contains(&s.agent) {
            agents.push(s.agent.clone());
        }
        if let Some(cwd) = s.cwd.as_deref() {
            *folders.entry(cwd).or_default() += 1;
        }
    }
    agents.sort_by(yardmaster_agents::vendor_order);
    let mut folders: Vec<(&Path, usize)> = folders.into_iter().collect();
    folders.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    (
        agents.iter().map(agent_facet).collect(),
        folders
            .into_iter()
            .map(|(d, _)| project_facet(d, home))
            .collect(),
    )
}

fn activity_options(request: &ActivityRequest, now_ms: u64) -> ActivityOptions {
    ActivityOptions {
        since_ms: since(request.days, now_ms),
        agent: request.agent.clone(),
        project: request
            .project
            .as_deref()
            .filter(|p| !p.is_empty())
            .map(PathBuf::from),
        risky_only: request.risky_only,
        query: request.query.clone(),
        limit: 0,
    }
}

/// The prompts the user typed, newest first.
#[must_use]
pub fn prompts_payload(
    sessions: &[Session],
    request: &ActivityRequest,
    roots: &PromptRoots,
) -> PromptsPayload {
    let now = now_ms();
    let home = yardmaster_agents::paths::home();
    let report = prompts(
        roots,
        sessions,
        &PromptOptions {
            since_ms: since(request.days, now),
            agent: request.agent.clone(),
            project: request
                .project
                .as_deref()
                .filter(|p| !p.is_empty())
                .map(PathBuf::from),
            query: request.query.clone(),
            limit: MAX_ROWS,
        },
    );
    let rows = report
        .prompts
        .iter()
        .enumerate()
        .map(|(n, p)| PromptRow {
            id: format!("p{n}"),
            agent: p.agent.clone(),
            agent_label: p.agent.label(),
            text: strip_control_keep_lines(&p.text),
            when: when_label(p.at_ms, true),
            age: age_label(p.at_ms, now),
            project: project_label(p.cwd.as_deref()),
            folder: p.cwd.as_deref().map(|c| tilde(c, home.as_deref())),
            session_key: p.session.and_then(|i| sessions.get(i)).map(sessions::key),
            first_only: p.source == PromptSource::FirstPrompt,
        })
        .collect();
    let mut summary = format!(
        "{} {}",
        plural(report.total, "prompt", "prompts"),
        range_label(request.days)
    );
    if report.prompts.len() < report.total {
        let _ = write!(summary, " · newest {} shown", report.prompts.len());
    }
    let mut agents: Vec<Agent> = report.agents.iter().map(|a| a.agent.clone()).collect();
    agents.sort_by(yardmaster_agents::vendor_order);
    let mut notes = Vec::new();
    let first: Vec<String> = report
        .agents
        .iter()
        .filter(|a| a.coverage == PromptCoverage::FirstPrompts)
        .map(|a| a.agent.label())
        .collect();
    if !first.is_empty() {
        notes.push(format!(
            "{} {} no prompt history: only each session's first prompt is shown.",
            join_names(&first),
            if first.len() == 1 { "keeps" } else { "keep" }
        ));
    }
    notes.extend(report.notes.iter().map(|n| strip_control(n)));
    if report.skipped_lines > 0 {
        notes.push(format!(
            "{} in the history files could not be read.",
            plural(report.skipped_lines as usize, "line", "lines")
        ));
    }
    PromptsPayload {
        rows,
        summary,
        agents: agents.iter().map(agent_facet).collect(),
        projects: report
            .projects
            .iter()
            .map(|p| project_facet(&p.cwd, home.as_deref()))
            .collect(),
        notes,
    }
}

/// The shell commands agents ran, newest first.
#[must_use]
pub fn commands_payload(
    sessions: &[Session],
    request: &ActivityRequest,
    cache: &ActivityCache,
) -> CommandsPayload {
    let started = Instant::now();
    let now = now_ms();
    let home = yardmaster_agents::paths::home();
    let mut options = activity_options(request, now);
    let picked = select(sessions, &options);
    let (read, unreadable) = cache.read(sessions, &picked, read_many);
    let refs: Vec<(usize, &SessionActivity)> = read.iter().map(|(i, a)| (*i, a.as_ref())).collect();
    options.limit = MAX_ROWS;
    let report = command_report(sessions, &refs, &options);
    let rows = report
        .commands
        .iter()
        .enumerate()
        .map(|(n, c)| CommandRowView {
            id: format!("c{n}"),
            agent: c.agent.clone(),
            agent_label: c.agent.label(),
            text: strip_control(&c.text),
            tool: c.tool.clone(),
            when: when_label(c.at_ms, c.timed),
            age: age_label(c.at_ms, now),
            timed: c.timed,
            project: project_label(c.cwd.as_deref()),
            folder: c.cwd.as_deref().map(|d| tilde(d, home.as_deref())),
            session_key: sessions::key(&sessions[c.session]),
            risks: c.risks.iter().map(|r| r.label().to_owned()).collect(),
        })
        .collect();
    let what = if request.risky_only {
        ("flagged command", "flagged commands")
    } else {
        ("command", "commands")
    };
    let mut summary = format!(
        "{} from {} {}",
        plural(report.total, what.0, what.1),
        plural(report.sessions, "session", "sessions"),
        range_label(request.days)
    );
    if !request.risky_only && report.risky > 0 {
        let _ = write!(summary, " · {} flagged", report.risky);
    }
    if report.commands.len() < report.total {
        let _ = write!(summary, " · newest {} shown", report.commands.len());
    }
    let mut notes = untimed_notes(&report.untimed, "command");
    if unreadable > 0 {
        notes.push(format!(
            "{} could not be read.",
            plural(unreadable, "transcript", "transcripts")
        ));
    }
    let (agents, projects) = session_facets(sessions, since(request.days, now), home.as_deref());
    CommandsPayload {
        rows,
        summary,
        detail: read_detail(picked.len(), started),
        agents,
        projects,
        notes,
    }
}

/// The files agents wrote or edited, per project.
#[must_use]
pub fn files_payload(
    sessions: &[Session],
    request: &ActivityRequest,
    cache: &ActivityCache,
) -> FilesPayload {
    let started = Instant::now();
    let now = now_ms();
    let home = yardmaster_agents::paths::home();
    let mut options = activity_options(request, now);
    options.risky_only = false;
    let picked = select(sessions, &options);
    let (read, unreadable) = cache.read(sessions, &picked, read_many);
    let refs: Vec<(usize, &SessionActivity)> = read.iter().map(|(i, a)| (*i, a.as_ref())).collect();
    options.limit = MAX_FILES_PER_PROJECT;
    let report = file_report(sessions, &refs, &options);
    let projects = report
        .projects
        .iter()
        .enumerate()
        .map(|(pn, p)| {
            let mut summary = plural(p.total, "file", "files");
            if p.files.len() < p.total {
                let _ = write!(summary, " · {} most recent shown", p.files.len());
            }
            let age = age_label(p.last_ms, now);
            if !age.is_empty() {
                let _ = write!(summary, " · {age}");
            }
            ProjectFilesView {
                id: format!("g{pn}"),
                project: project_label(p.project.as_deref()),
                folder: p.project.as_deref().map(|d| tilde(d, home.as_deref())),
                summary,
                files: p
                    .files
                    .iter()
                    .enumerate()
                    .map(|(fn_, f)| file_row(sessions, pn, fn_, f, home.as_deref(), now))
                    .collect(),
            }
        })
        .collect();
    let summary = format!(
        "{} in {} {} · {}",
        plural(report.files, "file", "files"),
        plural(report.projects.len(), "project", "projects"),
        range_label(request.days),
        plural(report.changes, "change", "changes"),
    );
    let mut notes = untimed_notes(&report.untimed, "change");
    if unreadable > 0 {
        notes.push(format!(
            "{} could not be read.",
            plural(unreadable, "transcript", "transcripts")
        ));
    }
    let (agents, projects_filter) =
        session_facets(sessions, since(request.days, now), home.as_deref());
    FilesPayload {
        projects,
        summary,
        detail: read_detail(picked.len(), started),
        agents,
        projects_filter,
        notes,
    }
}

fn file_row(
    sessions: &[Session],
    pn: usize,
    fn_: usize,
    f: &FileSummary,
    home: Option<&Path>,
    now: u64,
) -> FileRowView {
    let written = f.touches.iter().any(|t| t.kind == ActionKind::Write);
    let edited = f.touches.iter().any(|t| t.kind != ActionKind::Write);
    let latest = f.touches.first();
    FileRowView {
        id: format!("g{pn}f{fn_}"),
        path: f
            .relative
            .as_deref()
            .map_or_else(|| tilde(&f.path, home), |r| r.display().to_string()),
        full: f.path.display().to_string(),
        kinds: match (written, edited) {
            (true, true) => "written, edited",
            (true, false) => "written",
            _ => "edited",
        }
        .to_owned(),
        changes: plural(f.changes, "change", "changes"),
        agents: f.agents.clone(),
        agent_labels: join_names(&f.agents.iter().map(Agent::label).collect::<Vec<_>>()),
        when: when_label(f.last_ms, latest.is_none_or(|t| t.timed)),
        age: age_label(f.last_ms, now),
        session_key: latest
            .and_then(|t| sessions.get(t.session))
            .map(sessions::key)
            .unwrap_or_default(),
    }
}

fn untimed_notes(untimed: &[Agent], what: &str) -> Vec<String> {
    if untimed.is_empty() {
        return Vec::new();
    }
    let names: Vec<String> = untimed.iter().map(Agent::label).collect();
    vec![format!(
        "{} {} no time per {what}: those rows show the session's day.",
        join_names(&names),
        if names.len() == 1 {
            "records"
        } else {
            "record"
        }
    )]
}

fn read_detail(sessions: usize, started: Instant) -> String {
    format!(
        "Read {} in {:.1} s",
        plural(sessions, "session", "sessions"),
        started.elapsed().as_secs_f64()
    )
}

/// `A`, `A and B`, `A, B, and C`.
fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// `strip_control` per line, keeping the line breaks of a multi-line prompt.
fn strip_control_keep_lines(text: &str) -> String {
    text.split('\n')
        .map(strip_control)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Prompts typed into agents, newest first, from the sessions of the last scan.
///
/// # Errors
///
/// Returns a message when the task fails to run.
#[tauri::command]
pub async fn list_prompts(
    app: AppHandle,
    request: ActivityRequest,
) -> Result<PromptsPayload, String> {
    blocking(move || {
        let sessions = app.state::<SessionCache>().get();
        Ok(prompts_payload(
            &sessions,
            &request,
            &PromptRoots::from_env(),
        ))
    })
    .await
}

/// Shell commands agents ran, newest first, with risk flags.
///
/// # Errors
///
/// Returns a message when the task fails to run.
#[tauri::command]
pub async fn list_commands(
    app: AppHandle,
    request: ActivityRequest,
) -> Result<CommandsPayload, String> {
    blocking(move || {
        let sessions = app.state::<SessionCache>().get();
        Ok(commands_payload(
            &sessions,
            &request,
            &app.state::<ActivityCache>(),
        ))
    })
    .await
}

/// Files agents wrote or edited, per project.
///
/// # Errors
///
/// Returns a message when the task fails to run.
#[tauri::command]
pub async fn list_files(app: AppHandle, request: ActivityRequest) -> Result<FilesPayload, String> {
    blocking(move || {
        let sessions = app.state::<SessionCache>().get();
        Ok(files_payload(
            &sessions,
            &request,
            &app.state::<ActivityCache>(),
        ))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_join_like_a_sentence() {
        let names = |v: &[&str]| join_names(&v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        assert_eq!(names(&[]), "");
        assert_eq!(names(&["Cursor"]), "Cursor");
        assert_eq!(names(&["Cursor", "Pi"]), "Cursor and Pi");
        assert_eq!(
            names(&["Cursor", "Pi", "OpenCode"]),
            "Cursor, Pi, and OpenCode"
        );
    }

    #[test]
    fn requests_parse_with_defaults_and_agent_ids() {
        let r: ActivityRequest = serde_json::from_str(r#"{"days":30,"agent":"opencode"}"#).unwrap();
        assert_eq!(r.days, 30);
        assert_eq!(r.agent, Some(Agent::OpenCode));
        assert!(!r.risky_only);
        assert_eq!(agent_facet(&Agent::OpenCode).value, "opencode");
        assert_eq!(since(0, 1_000_000_000_000), None);
        assert_eq!(
            since(1, 1_000_000_000_000),
            Some(1_000_000_000_000 - 86_400_000)
        );
    }

    #[test]
    fn prompts_payload_keys_rows_like_the_session_list_and_notes_first_prompts() {
        let mut s = Session::new(Agent::Cursor, "c1".into(), PathBuf::from("x"));
        s.cwd = Some(PathBuf::from("/w/shop"));
        s.first_prompt = Some("token ghp_FakeFakeFakeFakeFakeFakeFake00000000 here".into());
        s.modified_ms = Some(now_ms());
        let payload = prompts_payload(
            &[s],
            &ActivityRequest {
                days: 7,
                ..ActivityRequest::default()
            },
            &PromptRoots::default(),
        );
        assert_eq!(payload.rows.len(), 1);
        let row = &payload.rows[0];
        assert_eq!(row.text, "token *** here");
        assert_eq!(row.session_key.as_deref(), Some("cursor:c1"));
        assert!(row.first_only);
        assert_eq!(row.project, "shop");
        assert_eq!(payload.summary, "1 prompt in the last 7 days");
        assert_eq!(
            payload.notes,
            vec![
                "Cursor keeps no prompt history: only each session's first prompt is shown."
                    .to_owned()
            ]
        );
    }

    #[test]
    fn lead_in_keeps_the_end_from_a_word() {
        assert_eq!(lead_in("short "), "short ");
        assert_eq!(
            lead_in("…the checkout e2e test fails one run in five, find "),
            "…one run in five, find "
        );
    }

    #[test]
    fn stems_are_safe_file_names() {
        let mut s = Session::new(Agent::ClaudeCode, "1a2b3c4d-5e".into(), PathBuf::from("x"));
        s.cwd = Some(PathBuf::from("/Users/me/My App: v2"));
        assert_eq!(file_stem(&s), "claude-code-my-app-v2-1a2b3c4d");
        s.cwd = None;
        s.id = String::new();
        assert_eq!(file_stem(&s), "claude-code");
    }

    #[test]
    fn export_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("yardmaster-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let transcript = dir.join("t.jsonl");
        std::fs::write(&transcript, "").unwrap();
        let s = Session::new(Agent::Codex, "abcd1234".into(), transcript);
        let first = export(&s, true, &dir).unwrap();
        let second = export(&s, true, &dir).unwrap();
        assert_eq!(first.file_name().unwrap(), "codex-abcd1234.md");
        assert_eq!(second.file_name().unwrap(), "codex-abcd1234-2.md");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn session_cache_caches_empty_list_invalidates_and_evicts_derived_keys() {
        let sessions = SessionCache::default();
        let derived = SessionDerivedCache::<u32>::default();
        let derived_hook = derived.clone();
        sessions.on_store(move |live| derived_hook.retain_keys(live));

        // Storing an empty list caches `Some([])` rather than looking empty/uncached.
        sessions.store(Vec::new());
        let empty = sessions.get();
        assert!(empty.is_empty());
        assert!(Arc::ptr_eq(&empty, &sessions.get()));

        let s1 = Session::new(Agent::Codex, "keep".into(), PathBuf::from("keep"));
        let s2 = Session::new(Agent::ClaudeCode, "gone".into(), PathBuf::from("gone"));
        let both = vec![s1.clone(), s2];
        sessions.store(both.clone());
        let _ = derived.read(&both, &[0, 1], |_, idxs| {
            idxs.iter().map(|&i| (i, Some(1))).collect()
        });
        assert_eq!(derived.len(), 2);

        // Next store drops s2: derived cache evicts it.
        sessions.store(vec![s1]);
        assert_eq!(derived.len(), 1);

        // Invalidate clears the cached Arc.
        sessions.invalidate();
        assert!(sessions.sessions.lock().unwrap().is_none());
    }

    #[test]
    fn session_cache_drops_a_scan_overtaken_by_invalidate() {
        let sessions = SessionCache::default();
        let before = sessions.generation();
        let stale = vec![Session::new(
            Agent::ClaudeCode,
            "pruned".into(),
            PathBuf::from("pruned"),
        )];
        // A prune lands while the scan runs: the scan's result is not cached.
        sessions.invalidate();
        assert!(!sessions.store_from(before, stale.clone()));
        assert!(sessions.sessions.lock().unwrap().is_none());
        // A scan started after the prune is.
        assert!(sessions.store_from(sessions.generation(), stale));
        assert!(sessions.sessions.lock().unwrap().is_some());
    }
}
