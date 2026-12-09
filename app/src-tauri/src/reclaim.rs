//! Reclaim actions for the main window: the prune preview, the prune itself (into the
//! Trash), and the archive of earlier batches. Every move and delete happens in
//! `yardmaster_agents::prune`; this module keeps the last preview so "Move to the Trash"
//! runs exactly the plan the user reviewed, and computes every label the view shows.

use std::fmt::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};
use yardmaster_agents::prune::{PruneItem, Refused, RestoreReport};
use yardmaster_agents::{kinds_label, Batch, ItemKind, PrunePlan, PruneReport, Scope, Selection};
use yardmaster_core::Agent;

use crate::sessions::{agent_slug, project_label, size_label, tilde};
use crate::view::human_age;

/// Items listed in a preview; the rest are counted.
const PREVIEW_ITEMS: usize = 50;

/// The last preview, kept until it is run or replaced. Managed Tauri state.
pub type PendingPlan = crate::util::PendingSlot<PrunePlan>;

/// Which group the view looks at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// Session transcripts.
    #[default]
    Sessions,
    /// Logs and temporary files agents leave behind.
    Caches,
    /// Agent-created git worktrees.
    Worktrees,
    /// Everything above.
    All,
}

impl What {
    fn scope(self) -> Scope {
        match self {
            Self::Sessions => Scope::SESSIONS,
            Self::Caches => Scope {
                caches: true,
                ..Scope::default()
            },
            Self::Worktrees => Scope {
                worktrees: true,
                ..Scope::default()
            },
            Self::All => Scope::ALL,
        }
    }
}

/// What the view asks to prune.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PruneRequest {
    /// Items not written for this many days.
    pub older_than_days: Option<u32>,
    /// Which group; sessions when absent.
    #[serde(default)]
    pub what: What,
    /// `claude-code`, `codex`, `gemini-cli`, `cursor`, `pi`, or `qwen-code`; all agents when absent.
    pub agent: Option<Agent>,
    /// Exact session ids.
    #[serde(default)]
    pub ids: Vec<String>,
}

impl PruneRequest {
    /// The selection for `yardmaster_agents::plan_prune`.
    #[must_use]
    pub fn selection(&self) -> Selection {
        Selection {
            ids: self.ids.clone(),
            older_than_ms: self
                .older_than_days
                .map(|d| u64::from(d).saturating_mul(86_400_000)),
            agent: self.agent.clone(),
            project: None,
            scope: self.what.scope(),
        }
    }
}

/// The dry run as the view shows it.
#[derive(Debug, Clone, Serialize)]
pub struct PrunePreview {
    /// Pass back to `run_prune` to execute this exact plan.
    pub plan_id: u64,
    /// Items that would move.
    pub count: usize,
    /// `1.2 GB`.
    pub size: String,
    /// `142 sessions and 3 worktrees · 1.2 GB`, or `Nothing to move`.
    pub summary: String,
    /// `3 stay: 2 running now, 1 written in the last 10 minutes`.
    pub refused: Option<String>,
    /// The largest items first, at most [`PREVIEW_ITEMS`].
    pub items: Vec<PreviewItem>,
    /// Items not listed.
    pub more: usize,
    /// The Trash folder they go to, home shortened to `~`; empty on Windows (the Recycle
    /// Bin has no folder to show).
    pub trash_dir: String,
}

/// One item in a preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PreviewItem {
    /// `kind:agent:id`.
    pub key: String,
    /// `session`, `debug log`, `worktree`, …
    pub kind: &'static str,
    /// `Claude Code`.
    pub agent: String,
    /// Title (a worktree's branch), the item's name, or `Untitled`.
    pub title: String,
    /// Project folder name.
    pub project: String,
    /// `Claude Code · app` for a session, `Codex · temporary clone` or
    /// `Claude Code · worktree · app` for the rest.
    pub detail: String,
    /// `40 days ago`.
    pub active: Option<String>,
    /// `3.1 MB`.
    pub size: String,
}

/// Result of a prune, restore, or delete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReclaimResult {
    /// `done`, `partial` (some refused or failed), or `nothing`.
    pub result: &'static str,
    /// One sentence.
    pub message: String,
}

/// The archive as the view shows it.
#[derive(Debug, Clone, Serialize)]
pub struct ArchivePayload {
    /// Bytes across all batches.
    pub bytes: u64,
    /// `1.2 GB`.
    pub total: String,
    /// The archive folder, home shortened.
    pub dir: String,
    /// Newest first.
    pub batches: Vec<BatchRow>,
    /// Unreadable batches.
    pub notes: Vec<String>,
}

/// One archived batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatchRow {
    /// Batch id, for restore and delete.
    pub id: String,
    /// `142 sessions and 2 worktrees`.
    pub title: String,
    /// `archived 3 days ago · Claude Code, Codex · yardmaster, app, +4`.
    pub detail: String,
    /// `1.2 GB`.
    pub size: String,
    /// Bytes.
    pub bytes: u64,
}

/// Label a plan for the view.
#[must_use]
pub fn preview(
    plan: &PrunePlan,
    plan_id: u64,
    now_s: u64,
    trash_dir: &Path,
    home: Option<&Path>,
) -> PrunePreview {
    let mut items: Vec<&PruneItem> = plan.items().iter().collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.bytes));
    let more = items.len().saturating_sub(PREVIEW_ITEMS);
    let n = plan.items().len();
    PrunePreview {
        plan_id,
        count: n,
        size: size_label(plan.bytes()),
        summary: if n == 0 {
            "Nothing to move".to_owned()
        } else {
            format!(
                "{} · {}",
                kinds_label(plan.items().iter().map(|i| i.kind)),
                size_label(plan.bytes())
            )
        },
        refused: refused_label(plan.refused()),
        items: items
            .into_iter()
            .take(PREVIEW_ITEMS)
            .map(|i| PreviewItem {
                key: format!(
                    "{}:{}:{}",
                    kind_slug(i.kind),
                    agent_slug(&i.agent),
                    i.session_id
                ),
                kind: i.kind.label(),
                agent: i.agent.label(),
                title: item_title(i),
                project: project_label(i.cwd.as_deref()),
                detail: item_detail(i),
                active: i.modified_ms.map(|ms| human_age(now_s, ms / 1000)),
                size: size_label(i.bytes),
            })
            .collect(),
        more,
        trash_dir: if trash_dir.as_os_str().is_empty() {
            String::new()
        } else {
            tilde(trash_dir, home)
        },
    }
}

/// The line under an item's title.
fn item_detail(item: &PruneItem) -> String {
    let base = kind_detail(item);
    match item.finished {
        Some(true) => format!("{base} · merged, nothing left to push"),
        Some(false) => format!("{base} · not merged into main yet; check first"),
        None => base,
    }
}

fn kind_detail(item: &PruneItem) -> String {
    let agent = item.agent.label();
    let project = item.cwd.as_deref().map(|c| project_label(Some(c)));
    match (item.kind, project) {
        (ItemKind::Session, project) => format!(
            "{agent} · {}",
            project.unwrap_or_else(|| project_label(None))
        ),
        (kind, Some(project)) => format!("{agent} · {} · {project}", kind.label()),
        (kind, None) => format!("{agent} · {}", kind.label()),
    }
}

/// The title, else the name for anything but a session (a debug log is named by its
/// session id, MCP logs by project and server), else `Untitled`.
fn item_title(item: &PruneItem) -> String {
    let title = item
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    match (title, item.kind) {
        (Some(t), _) => t.to_owned(),
        (None, ItemKind::Session) => "Untitled".to_owned(),
        (None, _) => item.session_id.clone(),
    }
}

/// `3 stay: 2 running now, 1 written in the last 10 minutes`.
fn refused_label(refused: &[Refused]) -> Option<String> {
    if refused.is_empty() {
        return None;
    }
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for r in refused {
        let label = r.reason.label();
        match counts.iter_mut().find(|(l, _)| *l == label) {
            Some((_, n)) => *n += 1,
            None => counts.push((label, 1)),
        }
    }
    let parts: Vec<String> = counts.iter().map(|(l, n)| format!("{n} {l}")).collect();
    Some(format!("{} stay: {}", refused.len(), parts.join(", ")))
}

/// Label what a prune did.
#[must_use]
pub fn prune_result(report: &PruneReport) -> ReclaimResult {
    let moved = report.moved.len();
    let mut message = if moved == 0 {
        "Nothing was moved.".to_owned()
    } else {
        format!(
            "Moved {} ({}) to the Trash. Emptying the Trash frees the space.",
            kinds_label(report.moved.iter().map(|a| a.kind)),
            size_label(report.bytes)
        )
    };
    if let Some(refused) = refused_label(&report.refused) {
        let _ = write!(message, " {refused} (checked again just now).");
    }
    if let Some(first) = report.failed.first() {
        let _ = write!(
            message,
            " {} could not be moved: {}",
            kinds_label(report.failed.iter().map(|f| f.kind)),
            first.error
        );
    }
    let clean = report.refused.is_empty() && report.failed.is_empty();
    ReclaimResult {
        result: match (moved, clean) {
            (0, true) => "nothing",
            (_, true) => "done",
            _ => "partial",
        },
        message,
    }
}

/// Label what a restore did.
#[must_use]
pub fn restore_result(report: &RestoreReport) -> ReclaimResult {
    let n = report.restored.len();
    let mut message = if n == 0 {
        "Nothing was restored.".to_owned()
    } else {
        format!(
            "Restored {} ({}).",
            plural(n, "item", "items"),
            size_label(report.bytes)
        )
    };
    if let Some((_, reason)) = report.skipped.first() {
        let _ = write!(
            message,
            " {} kept in the archive: {reason}.",
            plural(report.skipped.len(), "item", "items")
        );
    }
    ReclaimResult {
        result: match (n, report.skipped.is_empty()) {
            (0, true) => "nothing",
            (_, true) => "done",
            _ => "partial",
        },
        message,
    }
}

/// Label what deleting batches did.
#[must_use]
pub fn purge_result(results: &[yardmaster_agents::Result<u64>]) -> ReclaimResult {
    let freed = results
        .iter()
        .filter_map(|r| r.as_ref().ok())
        .fold(0u64, |a, b| a.saturating_add(*b));
    let deleted = results.iter().filter(|r| r.is_ok()).count();
    let mut message = if deleted == 0 {
        "Nothing was deleted.".to_owned()
    } else {
        format!("Deleted for good. Freed {}.", size_label(freed))
    };
    if let Some(Err(err)) = results.iter().find(|r| r.is_err()) {
        let _ = write!(message, " {err}");
    }
    ReclaimResult {
        result: match (deleted, deleted == results.len()) {
            (0, true) => "nothing",
            (_, true) => "done",
            _ => "partial",
        },
        message,
    }
}

/// Label the archive.
#[must_use]
pub fn archive_payload(
    batches: &[Batch],
    notes: Vec<String>,
    dir: &Path,
    now_s: u64,
    home: Option<&Path>,
) -> ArchivePayload {
    let bytes = batches.iter().fold(0u64, |a, b| a.saturating_add(b.bytes));
    ArchivePayload {
        bytes,
        total: size_label(bytes),
        dir: tilde(dir, home),
        batches: batches.iter().map(|b| batch_row(b, now_s)).collect(),
        notes,
    }
}

fn batch_row(batch: &Batch, now_s: u64) -> BatchRow {
    let mut agents: Vec<String> = Vec::new();
    let mut projects: Vec<String> = Vec::new();
    for s in &batch.sessions {
        let agent = s.agent.label();
        if !agents.contains(&agent) {
            agents.push(agent);
        }
        // Leftovers without a folder say nothing about projects; a session without one does.
        if s.cwd.is_none() && s.kind != ItemKind::Session {
            continue;
        }
        let project = project_label(s.cwd.as_deref());
        if !projects.contains(&project) {
            projects.push(project);
        }
    }
    agents.sort();
    let shown = projects.len().min(3);
    let mut project_list = projects[..shown].join(", ");
    if projects.len() > shown {
        let _ = write!(project_list, ", +{}", projects.len() - shown);
    }
    let mut detail = format!(
        "archived {} · {}",
        human_age(now_s, batch.created_at_ms / 1000),
        agents.join(", ")
    );
    if !project_list.is_empty() {
        let _ = write!(detail, " · {project_list}");
    }
    BatchRow {
        id: batch.id.clone(),
        title: kinds_label(batch.sessions.iter().map(|s| s.kind)),
        detail,
        size: size_label(batch.bytes),
        bytes: batch.bytes,
    }
}

fn kind_slug(kind: ItemKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use yardmaster_agents::prune::{ArchivedSession, PruneFailure, Pruned};
    use yardmaster_agents::PruneRefusal;

    use super::*;

    fn refused(reason: PruneRefusal) -> Refused {
        Refused {
            kind: ItemKind::Session,
            agent: Agent::Codex,
            session_id: "x".into(),
            title: None,
            cwd: None,
            bytes: 1,
            reason,
        }
    }

    #[test]
    fn requests_become_selections() {
        let req: PruneRequest =
            serde_json::from_str(r#"{"older_than_days":30,"agent":"codex"}"#).unwrap();
        let sel = req.selection();
        assert_eq!(sel.older_than_ms, Some(30 * 86_400_000));
        assert_eq!(sel.agent, Some(Agent::Codex));
        assert!(sel.ids.is_empty(), "{:?}", sel.ids);
        assert_eq!(sel.scope, Scope::SESSIONS);
        let empty: PruneRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(
            empty.selection(),
            Selection {
                scope: Scope::SESSIONS,
                ..Selection::default()
            }
        );
        let req: PruneRequest =
            serde_json::from_str(r#"{"older_than_days":7,"what":"worktrees"}"#).unwrap();
        let scope = req.selection().scope;
        assert!(!scope.sessions && !scope.caches && scope.worktrees);
    }

    #[test]
    fn items_are_labelled_by_kind() {
        let item = |kind: ItemKind, title: Option<&str>, cwd: Option<&str>| PruneItem {
            kind,
            agent: Agent::ClaudeCode,
            session_id: "app/mcp-logs-github".into(),
            title: title.map(str::to_owned),
            cwd: cwd.map(PathBuf::from),
            modified_ms: None,
            bytes: 1,
            root: PathBuf::from("/r"),
            paths: Vec::new(),
            finished: None,
        };
        let mut wt = item(ItemKind::Worktree, Some("feature"), Some("/w/app"));
        wt.finished = Some(true);
        assert_eq!(
            item_detail(&wt),
            "Claude Code · worktree · app · merged, nothing left to push"
        );
        wt.finished = Some(false);
        assert!(item_detail(&wt).ends_with("not merged into main yet; check first"));
        let mcp = item(ItemKind::McpLogs, None, Some("/w/app"));
        assert_eq!(item_title(&mcp), "app/mcp-logs-github");
        assert_eq!(item_detail(&mcp), "Claude Code · MCP logs · app");
        let session = item(ItemKind::Session, Some("  "), Some("/w/app"));
        assert_eq!(item_title(&session), "Untitled");
        assert_eq!(item_detail(&session), "Claude Code · app");
        let snapshot = item(ItemKind::ShellSnapshot, None, None);
        assert_eq!(item_detail(&snapshot), "Claude Code · shell snapshot");
        let worktree = item(ItemKind::Worktree, Some("feature-x"), Some("/w/app"));
        assert_eq!(item_title(&worktree), "feature-x");
    }

    #[test]
    fn refusals_are_counted_by_reason() {
        let label = refused_label(&[
            refused(PruneRefusal::Live),
            refused(PruneRefusal::RecentlyWritten { modified_ms: 1 }),
            refused(PruneRefusal::Live),
        ]);
        assert_eq!(
            label.as_deref(),
            Some("3 stay: 2 running now, 1 written in the last 10 minutes")
        );
        assert_eq!(refused_label(&[]), None);
    }

    #[test]
    fn prune_results_say_what_happened() {
        let mut report = PruneReport::default();
        assert_eq!(prune_result(&report).result, "nothing");
        report.moved.push(Pruned {
            kind: ItemKind::Session,
            agent: Agent::ClaudeCode,
            session_id: "a".into(),
            title: None,
            bytes: 2048,
        });
        report.bytes = 2048;
        let done = prune_result(&report);
        assert_eq!(done.result, "done");
        assert!(done.message.starts_with("Moved 1 session (2.0 KB)"));
        report.refused.push(refused(PruneRefusal::Live));
        report.failed.push(PruneFailure {
            kind: ItemKind::Worktree,
            agent: Agent::Codex,
            session_id: "b".into(),
            title: None,
            error: "disk full".into(),
        });
        let partial = prune_result(&report);
        assert_eq!(partial.result, "partial");
        assert!(partial.message.contains("1 stay: 1 running now"));
        assert!(partial
            .message
            .contains("1 worktree could not be moved: disk full"));
    }

    #[test]
    fn batches_are_summarised() {
        let session = |agent: Agent, cwd: &str| ArchivedSession {
            kind: ItemKind::Session,
            agent,
            session_id: "s".into(),
            title: None,
            cwd: Some(PathBuf::from(cwd)),
            modified_ms: None,
            root: PathBuf::from("/r"),
            store: None,
            entries: Vec::new(),
        };
        let batch = Batch {
            id: "1000".into(),
            created_at_ms: 1_000_000,
            bytes: 3 * 1024 * 1024,
            sessions: vec![
                session(Agent::Codex, "/w/a"),
                session(Agent::ClaudeCode, "/w/b"),
                session(Agent::Codex, "/w/a"),
                session(Agent::Codex, "/w/c"),
                session(Agent::Codex, "/w/d"),
            ],
        };
        let home = PathBuf::from("/home/u");
        let payload = archive_payload(
            &[batch],
            Vec::new(),
            Path::new("/home/u/archive"),
            1_000 + 3 * 86_400,
            Some(&home),
        );
        assert_eq!(payload.total, "3.0 MB");
        assert_eq!(payload.dir, "~/archive");
        let row = &payload.batches[0];
        assert_eq!(row.title, "5 sessions");
        assert_eq!(
            row.detail,
            "archived 3 days ago · Claude Code, Codex · a, b, c, +1"
        );

        let leftovers = Batch {
            id: "2000".into(),
            created_at_ms: 1_000_000,
            bytes: 1,
            sessions: vec![ArchivedSession {
                kind: ItemKind::TempClone,
                cwd: None,
                ..session(Agent::Codex, "/w/a")
            }],
        };
        let row = batch_row(&leftovers, 1_000 + 3 * 86_400);
        assert_eq!(row.title, "1 leftover");
        assert_eq!(row.detail, "archived 3 days ago · Codex");
    }
}
