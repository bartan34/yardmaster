//! The write path of the Config view: copy an MCP server to other agents, link or
//! unlink skills, install a skill from GitHub, edit a rule file or fix drift between
//! two. Every change is planned and applied in `yardmaster_agents::write`;
//! this module keeps the last plan so "Apply" runs exactly what the user reviewed (like
//! `reclaim::PendingPlan` does for Reclaim) and makes every label the view shows. It
//! never writes anything itself.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use yardmaster_agents::write::{
    apply_mcp_copy, apply_mcp_disconnect, apply_permission_edit, apply_rule_edit,
    apply_skill_install, apply_skill_links, apply_skill_update, apply_skill_updates,
    apply_statusline, Applied, DiffLine, DiffTag, McpCopyPlan, McpRemovePlan, OriginKind, Outcome,
    PermissionPlan, PlanKind, Planned, RuleChange, RuleEditPlan, SkillInstallPlan, SkillLinkPlan,
    SkillOrigin, SkillUpdateCheck, SkillUpdatePlan, SkillUpdatesPlan, StatusLineChange,
    StatusLinePlan, UpdateState, WriteReport,
};
use yardmaster_core::Agent;

use crate::sessions::{size_label, tilde};
pub use crate::util::next_plan_id;

/// A reviewed plan, ready to apply.
#[derive(Debug, Clone)]
pub enum WritePlan {
    /// Copy an MCP server to other agents (their own `mcp add` commands).
    Mcp(Box<McpCopyPlan>),
    /// Remove Yardmaster's own MCP server from agents (their own `mcp remove` commands).
    McpDisconnect(Box<McpRemovePlan>),
    /// Link or unlink skills.
    Skills(SkillLinkPlan),
    /// Install a skill from GitHub into `~/.agents/skills`.
    SkillInstall(Box<SkillInstallPlan>),
    /// Update a skill from its GitHub source; Yardmaster's data folder (the backup
    /// and the source record) was resolved when it was planned.
    SkillUpdate {
        /// The reviewed update.
        plan: Box<SkillUpdatePlan>,
        /// Yardmaster's data folder.
        data: PathBuf,
    },
    /// Update several skills from their GitHub sources; Yardmaster's data folder (the
    /// backups and source record) was resolved when they were planned.
    SkillUpdates {
        /// The reviewed batch of updates.
        plan: Box<SkillUpdatesPlan>,
        /// Yardmaster's data folder.
        data: PathBuf,
    },
    /// Replace a rule file (an edit, or a drift fix); the backup folder was resolved
    /// when it was planned.
    Rule {
        /// The reviewed change.
        plan: Box<RuleEditPlan>,
        /// Where the current bytes are copied before the file is replaced.
        backups: PathBuf,
    },
    /// Set up or undo Claude Code's status line relay (`statusLine.command` in its
    /// `settings.json`); the backup folder was resolved when it was planned.
    StatusLine {
        /// The reviewed change.
        plan: Box<StatusLinePlan>,
        /// Where the current file is copied before it is replaced.
        backups: PathBuf,
    },
    /// Change one permission setting (Claude Code's `permissions.*`, Codex's
    /// `approval_policy` / `sandbox_mode`); the backup folder was resolved when it was
    /// planned.
    Permission {
        /// The reviewed change.
        plan: Box<PermissionPlan>,
        /// Where the current file is copied before it is replaced.
        backups: PathBuf,
    },
}

impl WritePlan {
    /// Apply the plan. Blocking: an MCP copy runs each agent's own command, up to a
    /// minute apiece.
    #[must_use]
    pub fn apply(&self) -> WriteReport {
        match self {
            Self::Mcp(plan) => apply_mcp_copy(plan),
            Self::McpDisconnect(plan) => apply_mcp_disconnect(plan),
            Self::Skills(plan) => apply_skill_links(plan),
            Self::SkillInstall(plan) => {
                apply_skill_install(plan, yardmaster_core::config::data_dir().as_deref())
            }
            Self::SkillUpdate { plan, data } => apply_skill_update(plan, data),
            Self::SkillUpdates { plan, data } => apply_skill_updates(plan, data),
            Self::Rule { plan, backups } => apply_rule_edit(plan, backups),
            Self::StatusLine { plan, backups } => apply_statusline(plan, backups),
            Self::Permission { plan, backups } => apply_permission_edit(plan, backups),
        }
    }
}

/// The last preview, kept until it is applied or replaced. Managed Tauri state.
pub type PendingWrite = crate::util::PendingSlot<WritePlan>;

/// Copy one MCP server.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct McpCopyRequest {
    /// The server's name.
    pub name: String,
    /// The agent whose entry is copied; any agent when absent.
    pub from: Option<Agent>,
    /// The agents to copy to; every installed agent that lacks it when empty.
    #[serde(default)]
    pub to: Vec<Agent>,
}

/// Link skills into agents, or remove those links.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SkillLinkRequest {
    /// Skill folder names; every skill in `~/.agents/skills` when empty.
    #[serde(default)]
    pub names: Vec<String>,
    /// The agents to link into (or unlink from); every agent with a user-level skills
    /// folder when empty.
    #[serde(default)]
    pub agents: Vec<Agent>,
    /// Remove links instead of making them.
    #[serde(default)]
    pub unlink: bool,
}

/// Install a skill from GitHub.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SkillInstallRequest {
    /// `owner/repo`, `owner/repo/skill`, either with `@ref`, or a github.com address.
    pub spec: String,
}

/// Name one rule file (to read it, or to fix its drift).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RulePathRequest {
    /// Absolute path, as the Config payload gave it.
    pub path: PathBuf,
}

/// Replace the text of one rule file.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RuleEditRequest {
    /// Absolute path, as the Config payload gave it.
    pub path: PathBuf,
    /// The whole new text.
    pub text: String,
}

/// Restore one rule file from one of its backups: an edit whose new text is the
/// backup's.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RuleRestoreRequest {
    /// Absolute path, as the Config payload gave it.
    pub path: PathBuf,
    /// The backup's file name, as `list_rule_backups` gave it.
    pub backup: String,
}

/// The backups Yardmaster took of one rule file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleBackupsPayload {
    /// Tilde path of the rule file.
    pub file: String,
    /// Tilde path of the backup folder.
    pub folder: String,
    /// Newest first.
    pub rows: Vec<RuleBackupRow>,
    /// `Copies taken before each change Yardmaster saved…`, or why there are none.
    pub note: String,
}

/// One backup of a rule file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleBackupRow {
    /// The backup's file name, to pass back to `plan_rule_restore`.
    pub name: String,
    /// `3 Nov 2026, 14:02`.
    pub taken: String,
    /// `1.2 KB`.
    pub size: String,
    /// `Restoring adds 2 lines, removes 1`, or `Same as the file now`.
    pub change: String,
    /// It has the same lines as the file now: restoring changes nothing.
    pub same: bool,
}

/// The backups of `file` (tilde path) in `backups`, labelled for the view.
#[must_use]
pub fn rule_backups_payload(
    path: &Path,
    rows: &[yardmaster_agents::write::rules::RuleBackup],
    backups: &Path,
    home: Option<&Path>,
) -> RuleBackupsPayload {
    let note = if rows.is_empty() {
        "No backups yet: Yardmaster keeps one each time it saves this file.".to_owned()
    } else {
        "Copies taken before each change Yardmaster saved. Restoring is an edit: you see \
         the diff first, and the text it replaces is backed up too."
            .to_owned()
    };
    RuleBackupsPayload {
        file: tilde(path, home),
        folder: tilde(backups, home),
        rows: rows
            .iter()
            .map(|b| RuleBackupRow {
                name: b.name.clone(),
                taken: backup_time_label(b.taken_ms),
                size: size_label(b.bytes),
                change: restore_change_label(b.added, b.removed),
                same: b.added == 0 && b.removed == 0,
            })
            .collect(),
        note,
    }
}

/// `3 Nov 2026, 14:02` in local time.
fn backup_time_label(ms: u64) -> String {
    let label = yardmaster_agents::usage::local_format(ms, "%-d %b %Y, %H:%M");
    if label.is_empty() {
        "unknown time".to_owned()
    } else {
        label
    }
}

/// `Restoring adds 2 lines, removes 1`, or `Same as the file now`.
fn restore_change_label(added: usize, removed: usize) -> String {
    let lines = |n: usize| {
        if n == 1 {
            "1 line".to_owned()
        } else {
            format!("{n} lines")
        }
    };
    match (added, removed) {
        (0, 0) => "Same as the file now".to_owned(),
        (a, 0) => format!("Restoring adds {}", lines(a)),
        (0, r) => format!("Restoring removes {}", lines(r)),
        (a, r) => format!("Restoring adds {}, removes {r}", lines(a)),
    }
}

/// The preview of restoring a backup: the rule-edit preview with its own title,
/// button, and change kind. The plan is an ordinary edit (`plan_rule_edit` with the
/// backup's text), applied with a backup of the current text like any other.
#[must_use]
pub fn rule_restore_preview(
    plan_id: u64,
    plan: &RuleEditPlan,
    backups: &Path,
    home: Option<&Path>,
    taken_ms: u64,
) -> WritePreview {
    let mut shown = rule_preview(plan_id, plan, backups, home);
    let name = plan.kind.label();
    shown.title = format!("Restore {name} from {}", backup_time_label(taken_ms));
    if let Some(PreviewExtra::RuleEdit(view)) = shown.extra.as_mut() {
        view.apply = format!("Restore {name}");
        view.change = "restore";
    }
    shown
}

/// A rule file's text, for the editor to start from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleDocument {
    /// Absolute path, to pass back with the edited text.
    pub path: String,
    /// Tilde path.
    pub file: String,
    /// `CLAUDE.md`, `AGENTS.md`, or `GEMINI.md`.
    pub kind: String,
    /// `Loaded by Claude Code.`, `Loaded by Codex, Cursor, Copilot CLI and OpenCode.`
    pub readers: String,
    /// The file as it is on disk now.
    pub text: String,
}

/// The dry run as the view shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WritePreview {
    /// Pass back to `apply_write` to perform exactly this plan.
    pub plan_id: u64,
    /// `Copy figma to other agents`, `Link 3 skills`, `Unlink avoid-ai-writing`.
    pub title: String,
    /// Steps that change something; the Apply button's count.
    pub writes: usize,
    /// What will change first, then what is refused, then what is already in place.
    pub steps: Vec<WriteStepRow>,
    /// What a skill install or a rule change has to show beyond its one step.
    pub extra: Option<PreviewExtra>,
}

/// The parts of a preview that a list of steps cannot show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PreviewExtra {
    /// A skill fetched from GitHub, read into memory, not yet written.
    SkillInstall(SkillInstallView),
    /// A skill update: the files that change and the `SKILL.md` diff.
    SkillUpdate(SkillUpdateView),
    /// Several skill updates together: one expandable summary per skill.
    SkillUpdates(SkillUpdatesView),
    /// A rule file edit or a drift fix, as a line diff.
    RuleEdit(RuleEditView),
}

/// A skill update as the view shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillUpdateView {
    /// The folder name in `~/.agents/skills`.
    pub name: String,
    /// The apply button: `Update pdf`.
    pub apply: String,
    /// The source: `anthropics/skills/skills/pdf`.
    pub source: String,
    /// `Installed by Yardmaster` or `Installed by the skills CLI`.
    pub recorded_by: String,
    /// `a1b2c3d → e4f5a6b`, or `→ e4f5a6b` when the installed commit is not known.
    pub commits: String,
    /// `2 changed · 1 added · 1 removed · 3 unchanged`.
    pub headline: String,
    /// The folder was edited since it was installed.
    pub warning: Option<String>,
    /// Where the installed version moves: `~/Library/Application Support/…`.
    pub backup: String,
    /// Every file that changes.
    pub files: Vec<SkillChangeView>,
    /// What is wrong with the new `SKILL.md` against the Agent Skills specification.
    pub problems: Vec<String>,
    /// The `SKILL.md` diff (empty when it did not change).
    pub diff: Vec<DiffRowView>,
}

/// Several skill updates as the view shows them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillUpdatesView {
    /// The apply button: `Update 2 skills`.
    pub apply: String,
    /// Where the installed versions move: `~/Library/Application Support/…`.
    pub backup: String,
    /// One entry per planned skill (what will change first, then refused, then skipped).
    pub items: Vec<SkillUpdateItemView>,
}

/// One skill inside a batch update preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillUpdateItemView {
    /// Stable React key.
    pub key: String,
    /// `write`, `skip`, or `refuse`.
    pub kind: &'static str,
    /// For a write: change summary; otherwise why it is skipped or refused.
    pub detail: String,
    /// The skill's full update view (files, diff, warnings, problems).
    pub view: SkillUpdateView,
}

/// One file of a skill update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillChangeView {
    /// Relative path inside the skill.
    pub path: String,
    /// `added`, `changed`, or `removed`.
    pub change: &'static str,
    /// `1.2 KB` for the new version; empty for a removed file.
    pub size: String,
}

/// Where an installed skill came from, for the Skills list (no network).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillSourceView {
    /// The folder name in `~/.agents/skills`.
    pub name: String,
    /// `anthropics/skills/skills/pdf`.
    pub source: String,
    /// `Installed by Yardmaster` or `Installed by the skills CLI`.
    pub recorded_by: String,
    /// The folder was edited since it was installed.
    pub modified: bool,
}

/// One row of an update check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillUpdateRow {
    /// The folder name in `~/.agents/skills`.
    pub name: String,
    /// `current`, `available`, or `unknown`.
    pub state: &'static str,
    /// `Up to date`, `Update available`, or `Could not check`.
    pub label: String,
    /// Why it could not be checked, and whether it was edited by hand.
    pub note: Option<String>,
}

/// A skill install as the view shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillInstallView {
    /// The apply button: `Install pdf`.
    pub apply: String,
    /// The source as parsed: `anthropics/skills/pdf`.
    pub source: String,
    /// The first 7 characters of the commit that was read.
    pub commit: String,
    /// The skill's folder name, and what `~/.agents/skills/<name>` will be called.
    pub name: String,
    /// Its front-matter description.
    pub description: Option<String>,
    /// Tilde path of the folder that would be created.
    pub target: String,
    /// `6 files · 14.2 KB`.
    pub size: String,
    /// Every file, as it will be written.
    pub files: Vec<SkillFileView>,
    /// What is wrong with its `SKILL.md` against the Agent Skills specification.
    pub problems: Vec<String>,
    /// Other skills the repository has (when the source named the whole repository).
    pub others: Vec<String>,
    /// The text of `SKILL.md` (up to 64 KiB).
    pub skill_md: String,
    /// `skill_md` stops short of the file.
    pub skill_md_truncated: bool,
}

/// One file of a skill about to be installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillFileView {
    /// Relative path inside the skill.
    pub path: String,
    /// `1.2 KB`.
    pub size: String,
    /// It will be written with the executable bit.
    pub executable: bool,
}

/// A rule change as the view shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleEditView {
    /// The apply button: `Save CLAUDE.md`, `Replace with @AGENTS.md`.
    pub apply: String,
    /// Tilde path of the file.
    pub file: String,
    /// The project, tilde-shortened.
    pub project: Option<String>,
    /// `Loaded by Claude Code.`
    pub readers: String,
    /// `edit`, `drift_fix`, or `restore`.
    pub change: &'static str,
    /// `CLAUDE.md becomes @AGENTS.md`, `3 added, 1 removed`, or `No changes`.
    pub headline: String,
    /// A drift fix that stops some lines loading.
    pub warning: Option<String>,
    /// Where the current file is copied first: `~/Library/Application Support/…`.
    pub backup: String,
    /// Lines added.
    pub added: usize,
    /// Lines removed.
    pub removed: usize,
    /// Changed lines with three lines of context, gaps between hunks.
    pub diff: Vec<DiffRowView>,
}

/// One line of a diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffRowView {
    /// `context`, `add`, `remove`, or `gap`.
    pub tag: &'static str,
    /// Line number in the file as it is now.
    pub old: Option<u32>,
    /// Line number in the new text.
    pub new: Option<u32>,
    /// The line, without its ending.
    pub text: String,
}

/// One planned step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WriteStepRow {
    /// Stable React key.
    pub key: String,
    /// `Claude Code`.
    pub agent: String,
    /// The server or skill.
    pub item: String,
    /// `write`, `skip`, or `refuse`.
    pub kind: &'static str,
    /// For a write: the exact command or link. Otherwise why not.
    pub detail: String,
}

/// What applying a plan did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WriteResult {
    /// Steps written and verified.
    pub done: usize,
    /// Steps attempted and not verified.
    pub failed: usize,
    /// `2 done, 1 failed`, or `Nothing changed`.
    pub summary: String,
    /// Written and failed steps first, then refused, then skipped.
    pub rows: Vec<WriteResultRow>,
}

/// One applied step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WriteResultRow {
    /// Stable React key.
    pub key: String,
    /// `Claude Code`.
    pub agent: String,
    /// The server or skill.
    pub item: String,
    /// `done`, `skipped`, `refused`, or `failed`.
    pub outcome: &'static str,
    /// What was written, or why not.
    pub detail: String,
}

/// Label a dry run for the view.
#[must_use]
pub fn preview(plan_id: u64, title: &str, steps: &[Planned]) -> WritePreview {
    let mut rows: Vec<(u8, WriteStepRow)> = steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            (
                kind_rank(s.kind),
                WriteStepRow {
                    key: step_key(i, &s.agent, &s.item),
                    agent: s.agent.label(),
                    item: s.item.clone(),
                    kind: kind_label(s.kind),
                    detail: s.detail.clone(),
                },
            )
        })
        .collect();
    rows.sort_by_key(|(rank, _)| *rank);
    WritePreview {
        plan_id,
        title: title.to_owned(),
        writes: steps.iter().filter(|s| s.kind == PlanKind::Write).count(),
        steps: rows.into_iter().map(|(_, row)| row).collect(),
        extra: None,
    }
}

/// The preview of a skill install: its one step, and the plan's contents.
#[must_use]
pub fn skill_install_preview(
    plan_id: u64,
    plan: &SkillInstallPlan,
    home: Option<&Path>,
) -> WritePreview {
    let mut shown = preview(
        plan_id,
        &skill_install_title(&plan.name),
        std::slice::from_ref(&plan.step),
    );
    shown.extra = Some(PreviewExtra::SkillInstall(SkillInstallView {
        apply: skill_install_title(&plan.name),
        source: plan.source.clone(),
        commit: short_commit(&plan.commit),
        name: plan.name.clone(),
        description: plan.description.clone(),
        target: tilde(&plan.target, home),
        size: skill_size(plan.files.len(), plan.total_bytes),
        files: plan
            .files
            .iter()
            .map(|f| SkillFileView {
                path: f.path.clone(),
                size: size_label(f.bytes),
                executable: f.executable,
            })
            .collect(),
        problems: plan.problems.clone(),
        others: plan.others.clone(),
        skill_md: plan.skill_md.clone(),
        skill_md_truncated: plan.skill_md_truncated,
    }));
    shown
}

fn recorded_by(kind: OriginKind) -> String {
    match kind {
        OriginKind::Yardmaster => "Installed by Yardmaster".to_owned(),
        OriginKind::SkillsCli => "Installed by the skills CLI".to_owned(),
    }
}

/// The Skills list's source line for every skill whose source is known.
#[must_use]
pub fn skill_sources(origins: impl IntoIterator<Item = SkillOrigin>) -> Vec<SkillSourceView> {
    origins
        .into_iter()
        .map(|o| SkillSourceView {
            name: o.name,
            source: o.source,
            recorded_by: recorded_by(o.recorded_by),
            modified: o.modified == Some(true),
        })
        .collect()
}

/// Label an update check.
#[must_use]
pub fn skill_update_rows(checks: &[SkillUpdateCheck]) -> Vec<SkillUpdateRow> {
    checks
        .iter()
        .map(|c| {
            let (state, label) = match c.state {
                UpdateState::Current => ("current", "Up to date"),
                UpdateState::Available => ("available", "Update available"),
                UpdateState::Unknown => ("unknown", "Could not check"),
            };
            let mut notes: Vec<String> = c.detail.iter().cloned().collect();
            if c.modified {
                notes.push("edited since it was installed".to_owned());
            }
            SkillUpdateRow {
                name: c.name.clone(),
                state,
                label: label.to_owned(),
                note: (!notes.is_empty()).then(|| notes.join("; ")),
            }
        })
        .collect()
}

/// The preview of a skill update: its one step, the files, and the `SKILL.md` diff.
#[must_use]
pub fn skill_update_preview(
    plan_id: u64,
    plan: &SkillUpdatePlan,
    backups: &Path,
    home: Option<&Path>,
) -> WritePreview {
    let title = format!("Update {}", plan.name);
    let mut shown = preview(plan_id, &title, std::slice::from_ref(&plan.step));
    shown.extra = Some(PreviewExtra::SkillUpdate(skill_update_view(
        plan, backups, home,
    )));
    shown
}

/// The preview of updating several skills together: one expandable entry per skill,
/// writable ones first, then refusals, then already up to date.
#[must_use]
pub fn skill_updates_preview(
    plan_id: u64,
    plan: &SkillUpdatesPlan,
    backups: &Path,
    home: Option<&Path>,
) -> WritePreview {
    let plans = plan.plans();
    let writes = plan.writes();
    let title = skill_updates_title(plans, writes);
    let apply = if writes == 1 {
        plans.iter().find(|p| p.writes()).map_or_else(
            || "Update 1 skill".to_owned(),
            |p| format!("Update {}", p.name),
        )
    } else {
        format!("Update {writes} skills")
    };
    let steps: Vec<Planned> = plans.iter().map(|p| p.step.clone()).collect();
    let mut shown = preview(plan_id, &title, &steps);
    let mut ranked: Vec<(u8, SkillUpdateItemView)> = plans
        .iter()
        .enumerate()
        .map(|(i, p)| {
            (
                kind_rank(p.step.kind),
                SkillUpdateItemView {
                    key: step_key(i, &p.step.agent, &p.step.item),
                    kind: kind_label(p.step.kind),
                    detail: p.step.detail.clone(),
                    view: skill_update_view(p, backups, home),
                },
            )
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    shown.extra = Some(PreviewExtra::SkillUpdates(SkillUpdatesView {
        apply,
        backup: tilde(backups, home),
        items: ranked.into_iter().map(|(_, item)| item).collect(),
    }));
    shown
}

fn skill_updates_title(plans: &[SkillUpdatePlan], writes: usize) -> String {
    match writes {
        1 => plans.iter().find(|p| p.writes()).map_or_else(
            || "Update 1 skill".to_owned(),
            |p| format!("Update {}", p.name),
        ),
        n if n > 1 => format!("Update {n} skills"),
        _ => match plans {
            [] => "Update skills".to_owned(),
            [one] => format!("Update {}", one.name),
            many => format!("Update {} skills", many.len()),
        },
    }
}

fn skill_update_view(
    plan: &SkillUpdatePlan,
    backups: &Path,
    home: Option<&Path>,
) -> SkillUpdateView {
    let mut files: Vec<SkillChangeView> = Vec::new();
    for (list, change) in [(&plan.changed, "changed"), (&plan.added, "added")] {
        files.extend(list.iter().map(|f| SkillChangeView {
            path: f.path.clone(),
            change,
            size: size_label(f.bytes),
        }));
    }
    files.extend(plan.removed.iter().map(|p| SkillChangeView {
        path: p.clone(),
        change: "removed",
        size: String::new(),
    }));
    let from = plan.from_commit.as_deref().map(short_commit);
    let commits = if plan.commit.is_empty() {
        String::new()
    } else {
        match from {
            Some(from) => format!("{from} → {}", short_commit(&plan.commit)),
            None => format!("→ {}", short_commit(&plan.commit)),
        }
    };
    let headline = if plan.step.kind == PlanKind::Write {
        format!(
            "{} changed · {} added · {} removed · {} unchanged",
            plan.changed.len(),
            plan.added.len(),
            plan.removed.len(),
            plan.unchanged
        )
    } else {
        plan.step.detail.clone()
    };
    SkillUpdateView {
        name: plan.name.clone(),
        apply: format!("Update {}", plan.name),
        source: plan.source.clone(),
        recorded_by: if plan.source.is_empty() {
            String::new()
        } else {
            recorded_by(plan.recorded_by)
        },
        commits,
        headline,
        warning: plan.modified.then(|| {
            "Edited since it was installed: those edits move to the backup with the old \
             version"
                .to_owned()
        }),
        backup: tilde(backups, home),
        files,
        problems: plan.problems.clone(),
        diff: plan.skill_md_diff.iter().map(diff_row).collect(),
    }
}

/// The preview of a rule edit or drift fix: its one step, and the diff.
#[must_use]
pub fn rule_preview(
    plan_id: u64,
    plan: &RuleEditPlan,
    backups: &Path,
    home: Option<&Path>,
) -> WritePreview {
    let name = plan.kind.label();
    let (title, apply, headline, warning, change) = match &plan.change {
        RuleChange::Edit => (
            format!("Edit {name}"),
            format!("Save {name}"),
            edit_headline(plan.added, plan.removed),
            None,
            "edit",
        ),
        RuleChange::DriftFix {
            import,
            lines_only_here,
            ..
        } => (
            format!("Fix drift: {name} imports AGENTS.md"),
            format!("Replace with {import}"),
            format!("{name} becomes {import}"),
            lost_lines_warning(*lines_only_here),
            "drift_fix",
        ),
    };
    let mut shown = preview(plan_id, &title, std::slice::from_ref(&plan.step));
    shown.extra = Some(PreviewExtra::RuleEdit(RuleEditView {
        apply,
        file: tilde(&plan.path, home),
        project: plan.project.as_deref().map(|p| tilde(p, home)),
        readers: readers_label(&plan.readers),
        change,
        headline,
        warning,
        backup: tilde(backups, home),
        added: plan.added,
        removed: plan.removed,
        diff: plan.diff.iter().map(diff_row).collect(),
    }));
    shown
}

/// A status line change as the view shows it: the rule-edit diff view, with its own
/// title, button, and headline.
#[must_use]
pub fn statusline_preview(
    plan_id: u64,
    plan: &StatusLinePlan,
    backups: &Path,
    home: Option<&Path>,
) -> WritePreview {
    let (title, apply, headline) = match &plan.change {
        Some(StatusLineChange::Add) => (
            "Show Claude Code's limits",
            "Set up",
            "Adds a status line that hands its input to Yardmaster and shows the limits".to_owned(),
        ),
        Some(StatusLineChange::Wrap { command }) => (
            "Show Claude Code's limits",
            "Set up",
            format!(
                "Your status line ({command}) keeps running; its input goes to Yardmaster first"
            ),
        ),
        Some(StatusLineChange::Unwrap { command }) => (
            "Undo the limits setup",
            "Undo",
            format!("Your status line goes back to {command}"),
        ),
        Some(StatusLineChange::Remove) => (
            "Undo the limits setup",
            "Undo",
            "Removes the status line Yardmaster added".to_owned(),
        ),
        None => (
            "Claude Code's status line",
            "Nothing to do",
            plan.step.detail.clone(),
        ),
    };
    let mut shown = preview(plan_id, title, std::slice::from_ref(&plan.step));
    if plan.change.is_some() {
        shown.extra = Some(PreviewExtra::RuleEdit(RuleEditView {
            apply: apply.to_owned(),
            file: tilde(&plan.path, home),
            project: None,
            readers: readers_label(&[Agent::ClaudeCode]),
            change: "status_line",
            headline,
            warning: None,
            backup: tilde(backups, home),
            added: plan.added,
            removed: plan.removed,
            diff: plan.diff.iter().map(diff_row).collect(),
        }));
    }
    shown
}

/// A permission change as the view shows it: the rule-edit diff view.
#[must_use]
pub fn permission_preview(
    plan_id: u64,
    agent: &Agent,
    plan: &PermissionPlan,
    backups: &Path,
    home: Option<&Path>,
) -> WritePreview {
    let title = format!("Change {}", plan.setting);
    let mut shown = preview(plan_id, &title, std::slice::from_ref(&plan.step));
    if plan.writes() {
        let warning = permission_warning(&plan.setting, &plan.values);
        shown.extra = Some(PreviewExtra::RuleEdit(RuleEditView {
            apply: "Save".to_owned(),
            file: tilde(&plan.path, home),
            project: None,
            readers: readers_label(std::slice::from_ref(agent)),
            change: "permissions",
            headline: plan.step.detail.clone(),
            warning,
            backup: tilde(backups, home),
            added: plan.added,
            removed: plan.removed,
            diff: plan.diff.iter().map(diff_row).collect(),
        }));
    }
    shown
}

/// A caution for the settings that let an agent act without asking.
fn permission_warning(setting: &str, values: &[String]) -> Option<String> {
    let value = values.first().map(String::as_str);
    match (setting, value) {
        ("approval_policy", Some("never")) => {
            Some("Codex will run commands without asking; failures go back to the model".to_owned())
        }
        ("permissions.defaultMode", Some("acceptEdits")) => {
            Some("Claude Code will edit files without asking".to_owned())
        }
        ("permissions.allow", _) if values.iter().any(|v| v == "Bash" || v == "Bash(*)") => {
            Some("Bash without a specifier lets Claude Code run any command".to_owned())
        }
        _ => None,
    }
}

/// A rule file's text and who loads it.
#[must_use]
pub fn rule_document(
    path: &Path,
    kind: &str,
    readers: &[Agent],
    text: String,
    home: Option<&Path>,
) -> RuleDocument {
    RuleDocument {
        path: path.display().to_string(),
        file: tilde(path, home),
        kind: kind.to_owned(),
        readers: readers_label(readers),
        text,
    }
}

/// `Install pdf`.
#[must_use]
pub fn skill_install_title(name: &str) -> String {
    format!("Install {name}")
}

/// `a1b2c3d` from a 40-character commit.
fn short_commit(commit: &str) -> String {
    commit.chars().take(7).collect()
}

/// `1 file · 120 B`, `6 files · 14.2 KB`.
fn skill_size(files: usize, bytes: u64) -> String {
    let noun = if files == 1 { "file" } else { "files" };
    format!("{files} {noun} · {}", size_label(bytes))
}

/// `No changes`, `2 added`, `1 removed`, `3 added, 1 removed`.
fn edit_headline(added: usize, removed: usize) -> String {
    match (added, removed) {
        (0, 0) => "No changes".to_owned(),
        (a, 0) => format!("{a} added"),
        (0, r) => format!("{r} removed"),
        (a, r) => format!("{a} added, {r} removed"),
    }
}

/// What a drift fix makes the agent stop loading, or nothing to say.
fn lost_lines_warning(lines: usize) -> Option<String> {
    match lines {
        0 => None,
        1 => Some("1 line only in this file will stop loading (kept in the backup)".to_owned()),
        n => Some(format!(
            "{n} lines only in this file will stop loading (kept in the backup)"
        )),
    }
}

/// `Loaded by Claude Code.`, `Loaded by Codex and Cursor.`, `Loaded by A, B and C.`
fn readers_label(readers: &[Agent]) -> String {
    let names: Vec<String> = readers.iter().map(Agent::label).collect();
    match names.as_slice() {
        [] => "No agent loads it.".to_owned(),
        [one] => format!("Loaded by {one}."),
        [init @ .., last] => format!("Loaded by {} and {last}.", init.join(", ")),
    }
}

fn diff_row(line: &DiffLine) -> DiffRowView {
    DiffRowView {
        tag: match line.tag {
            DiffTag::Context => "context",
            DiffTag::Add => "add",
            DiffTag::Remove => "remove",
            DiffTag::Gap => "gap",
        },
        old: line.old,
        new: line.new,
        text: line.text.clone(),
    }
}

/// Label what applying a plan did.
#[must_use]
pub fn result(report: &WriteReport) -> WriteResult {
    let (done, failed) = (report.done(), report.failed());
    let mut rows: Vec<(u8, WriteResultRow)> = report
        .results
        .iter()
        .enumerate()
        .map(|(i, a)| (outcome_rank(a), result_row(i, a)))
        .collect();
    rows.sort_by_key(|(rank, _)| *rank);
    WriteResult {
        done,
        failed,
        summary: summary(done, failed),
        rows: rows.into_iter().map(|(_, row)| row).collect(),
    }
}

/// `Copy figma to other agents`.
#[must_use]
pub fn mcp_title(name: &str) -> String {
    format!("Copy {name} to other agents")
}

/// `Link tdd`, `Link 3 skills`, `Unlink avoid-ai-writing`. The skills are the ones the
/// request named, or, for a request for all of them, the ones the plan has steps for.
#[must_use]
pub fn skills_title(unlink: bool, names: &[String], steps: &[Planned]) -> String {
    let source: Vec<&str> = if names.is_empty() {
        // A request for every skill is named by the skills that get a link (or lose
        // one); when nothing changes, by all the skills it looked at.
        let writes: Vec<&str> = steps
            .iter()
            .filter(|s| s.kind == PlanKind::Write)
            .map(|s| s.item.as_str())
            .collect();
        if writes.is_empty() {
            steps.iter().map(|s| s.item.as_str()).collect()
        } else {
            writes
        }
    } else {
        names.iter().map(String::as_str).collect()
    };
    let mut items: Vec<&str> = Vec::new();
    for item in source {
        if !items.contains(&item) {
            items.push(item);
        }
    }
    let verb = if unlink { "Unlink" } else { "Link" };
    match items.as_slice() {
        [] => format!("{verb} skills"),
        [one] => format!("{verb} {one}"),
        many => format!("{verb} {} skills", many.len()),
    }
}

fn result_row(index: usize, applied: &Applied) -> WriteResultRow {
    WriteResultRow {
        key: step_key(index, &applied.agent, &applied.item),
        agent: applied.agent.label(),
        item: applied.item.clone(),
        outcome: outcome_label(applied.outcome),
        detail: applied.detail.clone(),
    }
}

fn step_key(index: usize, agent: &Agent, item: &str) -> String {
    format!("{index}:{}:{item}", agent.label())
}

fn summary(done: usize, failed: usize) -> String {
    match (done, failed) {
        (0, 0) => "Nothing changed".to_owned(),
        (done, 0) => format!("{done} done"),
        (0, failed) => format!("{failed} failed"),
        (done, failed) => format!("{done} done, {failed} failed"),
    }
}

fn kind_label(kind: PlanKind) -> &'static str {
    match kind {
        PlanKind::Write => "write",
        PlanKind::Skip => "skip",
        PlanKind::Refuse => "refuse",
    }
}

fn outcome_label(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Done => "done",
        Outcome::Skipped => "skipped",
        Outcome::Refused => "refused",
        Outcome::Failed => "failed",
    }
}

/// Sort key for a dry run: what changes first, then what is refused (the user may want
/// to act on it), then what is already in place.
fn kind_rank(kind: PlanKind) -> u8 {
    match kind {
        PlanKind::Write => 0,
        PlanKind::Refuse => 1,
        PlanKind::Skip => 2,
    }
}

/// Sort key for a result: what happened first, with failures right after, then refusals,
/// then what was already in place.
fn outcome_rank(applied: &Applied) -> u8 {
    match applied.outcome {
        Outcome::Done => 0,
        Outcome::Failed => 1,
        Outcome::Refused => 2,
        Outcome::Skipped => 3,
    }
}

#[cfg(test)]
mod tests {
    use yardmaster_agents::config::{Drift, DriftState, Inventory, RuleFile, RuleKind, Scope};
    use yardmaster_agents::write::{plan_drift_fix, plan_rule_edit};

    use super::*;

    fn planned(agent: Agent, item: &str, kind: PlanKind, detail: &str) -> Planned {
        Planned {
            agent,
            item: item.to_owned(),
            kind,
            detail: detail.to_owned(),
        }
    }

    fn applied(agent: Agent, item: &str, outcome: Outcome, detail: &str) -> Applied {
        Applied {
            agent,
            item: item.to_owned(),
            outcome,
            detail: detail.to_owned(),
        }
    }

    #[test]
    fn requests_deserialize_with_defaults() {
        let copy: McpCopyRequest = serde_json::from_str(
            r#"{"name":"figma","from":"claude-code","to":["codex","opencode"]}"#,
        )
        .unwrap();
        assert_eq!(copy.name, "figma");
        assert_eq!(copy.from, Some(Agent::ClaudeCode));
        assert_eq!(copy.to, vec![Agent::Codex, Agent::OpenCode]);
        let bare: McpCopyRequest = serde_json::from_str(r#"{"name":"figma","from":null}"#).unwrap();
        assert_eq!(bare.from, None);
        assert!(bare.to.is_empty(), "{:?}", bare.to);

        let links: SkillLinkRequest =
            serde_json::from_str(r#"{"names":["tdd"],"agents":["gemini-cli"],"unlink":true}"#)
                .unwrap();
        assert_eq!(links.names, vec!["tdd".to_owned()]);
        assert_eq!(links.agents, vec![Agent::GeminiCli]);
        assert!(links.unlink);
        let all: SkillLinkRequest = serde_json::from_str("{}").unwrap();
        assert!(all.names.is_empty() && all.agents.is_empty() && !all.unlink);
    }

    #[test]
    fn a_preview_counts_writes_and_lists_changes_first() {
        let steps = [
            planned(Agent::ClaudeCode, "figma", PlanKind::Skip, "already there"),
            planned(
                Agent::Cursor,
                "figma",
                PlanKind::Refuse,
                "Cursor has no command that adds a server",
            ),
            planned(
                Agent::Codex,
                "figma",
                PlanKind::Write,
                "codex mcp add figma --url https://mcp.example.com/mcp",
            ),
        ];
        let shown = preview(7, "Copy figma to other agents", &steps);
        assert_eq!(shown.plan_id, 7);
        assert_eq!(shown.title, "Copy figma to other agents");
        assert_eq!(shown.writes, 1);
        let order: Vec<(&str, &str)> = shown
            .steps
            .iter()
            .map(|s| (s.agent.as_str(), s.kind))
            .collect();
        assert_eq!(
            order,
            [
                ("Codex", "write"),
                ("Cursor", "refuse"),
                ("Claude Code", "skip")
            ]
        );
        assert_eq!(
            shown.steps[0].detail,
            "codex mcp add figma --url https://mcp.example.com/mcp"
        );
        let keys: std::collections::BTreeSet<&str> =
            shown.steps.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys.len(), 3, "keys are unique");
    }

    #[test]
    fn an_empty_plan_has_nothing_to_apply() {
        let shown = preview(1, "Link skills", &[]);
        assert_eq!(shown.writes, 0);
        assert!(shown.steps.is_empty(), "{:?}", shown.steps);
    }

    #[test]
    fn same_order_within_a_kind() {
        let steps = [
            planned(Agent::Codex, "a", PlanKind::Write, "x"),
            planned(Agent::Codex, "b", PlanKind::Skip, "y"),
            planned(Agent::Cursor, "a", PlanKind::Write, "z"),
            planned(Agent::Cursor, "b", PlanKind::Skip, "w"),
        ];
        let shown = preview(1, "Link 2 skills", &steps);
        let order: Vec<(&str, &str)> = shown
            .steps
            .iter()
            .map(|s| (s.agent.as_str(), s.item.as_str()))
            .collect();
        assert_eq!(
            order,
            [
                ("Codex", "a"),
                ("Cursor", "a"),
                ("Codex", "b"),
                ("Cursor", "b")
            ]
        );
    }

    #[test]
    fn results_are_summarised() {
        assert_eq!(summary(0, 0), "Nothing changed");
        assert_eq!(summary(2, 0), "2 done");
        assert_eq!(summary(0, 1), "1 failed");
        assert_eq!(summary(2, 1), "2 done, 1 failed");

        let report = WriteReport {
            results: vec![
                applied(Agent::Cursor, "figma", Outcome::Refused, "no command"),
                applied(Agent::OpenCode, "figma", Outcome::Skipped, "already there"),
                applied(Agent::Codex, "figma", Outcome::Failed, "not verified"),
                applied(
                    Agent::ClaudeCode,
                    "figma",
                    Outcome::Done,
                    "added to ~/.claude.json",
                ),
                applied(Agent::GeminiCli, "figma", Outcome::Done, "added"),
            ],
        };
        let shown = result(&report);
        assert_eq!((shown.done, shown.failed), (2, 1));
        assert_eq!(shown.summary, "2 done, 1 failed");
        let order: Vec<(&str, &str)> = shown
            .rows
            .iter()
            .map(|r| (r.agent.as_str(), r.outcome))
            .collect();
        assert_eq!(
            order,
            [
                ("Claude Code", "done"),
                ("Gemini CLI", "done"),
                ("Codex", "failed"),
                ("Cursor", "refused"),
                ("OpenCode", "skipped"),
            ]
        );
        assert_eq!(shown.rows[0].detail, "added to ~/.claude.json");
        assert_eq!(result(&WriteReport::default()).summary, "Nothing changed");
    }

    #[test]
    fn titles_name_the_work() {
        assert_eq!(mcp_title("figma"), "Copy figma to other agents");
        let names = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let steps = [
            planned(Agent::Codex, "tdd", PlanKind::Write, "x"),
            planned(Agent::Cursor, "tdd", PlanKind::Write, "x"),
            planned(Agent::Codex, "research", PlanKind::Skip, "x"),
            planned(Agent::Codex, "grilling", PlanKind::Skip, "x"),
        ];
        assert_eq!(skills_title(false, &names(&["tdd"]), &steps), "Link tdd");
        assert_eq!(
            skills_title(true, &names(&["avoid-ai-writing"]), &steps),
            "Unlink avoid-ai-writing"
        );
        assert_eq!(
            skills_title(false, &names(&["a", "b", "a"]), &steps),
            "Link 2 skills"
        );
        assert_eq!(
            skills_title(false, &[], &steps),
            "Link tdd",
            "only the skills that get a link are named"
        );
        let nothing = [
            planned(Agent::Codex, "research", PlanKind::Skip, "x"),
            planned(Agent::Codex, "grilling", PlanKind::Refuse, "x"),
        ];
        assert_eq!(skills_title(false, &[], &nothing), "Link 2 skills");
        assert_eq!(skills_title(true, &[], &[]), "Unlink skills");
    }

    #[test]
    fn a_plan_is_applied_once_and_only_by_its_id() {
        let pending = PendingWrite::default();
        let plan = |name: &str| {
            WritePlan::Skills(
                // No such skill exists in an empty skills folder; the plan has no steps.
                yardmaster_agents::write::plan_skill_unlinks(
                    &yardmaster_agents::ConfigRoots::under("/nonexistent-home-for-test"),
                    &[name.to_owned()],
                    &[Agent::Codex],
                )
                .unwrap(),
            )
        };
        assert_eq!(
            pending.take_or_stale(1).unwrap_err(),
            crate::util::STALE_PREVIEW,
            "nothing is pending"
        );
        pending.store(1, plan("a"));
        assert_eq!(
            pending.take_or_stale(2).unwrap_err(),
            crate::util::STALE_PREVIEW,
            "wrong id"
        );
        // Wrong id leaves the plan pending; a newer store replaces it.
        pending.store(3, plan("b"));
        assert_eq!(
            pending.take_or_stale(1).unwrap_err(),
            crate::util::STALE_PREVIEW,
            "replaced by a newer one"
        );
        assert!(pending.take_or_stale(3).is_ok());
        assert_eq!(
            pending.take_or_stale(3).unwrap_err(),
            crate::util::STALE_PREVIEW,
            "taken once"
        );
    }

    #[test]
    fn plan_ids_increase() {
        let a = next_plan_id();
        let b = next_plan_id();
        assert!(b > a);
    }

    /// A scratch folder with a rule file in it, and an inventory that knows the file.
    fn rule_fixture(name: &str, kind: RuleKind, text: &str) -> (PathBuf, Inventory) {
        let dir = std::env::temp_dir().join(format!(
            "yardmaster-write-view-{}-{name}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(kind.label());
        std::fs::write(&path, text).unwrap();
        let inv = Inventory {
            rules: vec![RuleFile {
                kind,
                readers: kind.readers(),
                scope: Scope::Project,
                project: Some(dir.clone()),
                path: path.clone(),
                bytes: text.len() as u64,
                lines: 1,
                modified_ms: None,
                imports: Vec::new(),
                link_to: None,
                tokens: 0,
                reach: yardmaster_agents::config::RuleReach::default(),
            }],
            ..Inventory::default()
        };
        (path, inv)
    }

    #[test]
    fn an_edit_preview_has_a_diff_and_one_step() {
        let (path, inv) = rule_fixture("edit", RuleKind::ClaudeMd, "# Rules\nold\n");
        let plan = plan_rule_edit(&inv, &path, "# Rules\nnew\nmore\n").unwrap();
        let backups = PathBuf::from("/Users/me/Library/rule-backups");
        let shown = rule_preview(9, &plan, &backups, Some(Path::new("/Users/me")));
        assert_eq!(shown.title, "Edit CLAUDE.md");
        assert_eq!(shown.writes, 1);
        assert_eq!(shown.steps.len(), 1);
        let Some(PreviewExtra::RuleEdit(view)) = shown.extra else {
            panic!("a rule edit has its own preview");
        };
        assert_eq!(view.apply, "Save CLAUDE.md");
        assert_eq!(view.change, "edit");
        assert_eq!(view.headline, "2 added, 1 removed");
        assert_eq!(view.warning, None);
        assert_eq!(view.backup, "~/Library/rule-backups");
        assert_eq!(view.readers, "Loaded by Claude Code and Pi.");
        assert!(view
            .diff
            .iter()
            .any(|r| r.tag == "remove" && r.text == "old"));
        assert!(view.diff.iter().any(|r| r.tag == "add" && r.text == "new"));

        let same = plan_rule_edit(&inv, &path, "# Rules\nold\n").unwrap();
        let shown = rule_preview(10, &same, &backups, None);
        assert_eq!(shown.writes, 0, "nothing to save");
        let Some(PreviewExtra::RuleEdit(view)) = shown.extra else {
            panic!("a rule edit has its own preview");
        };
        assert_eq!(view.headline, "No changes");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_drift_fix_preview_names_the_import_and_the_lines_that_stop_loading() {
        let (claude, mut inv) = rule_fixture(
            "drift",
            RuleKind::ClaudeMd,
            "# Rules\nonly here one\nonly here two\n",
        );
        let agents = claude.with_file_name("AGENTS.md");
        std::fs::write(&agents, "# Rules\nshared\n").unwrap();
        inv.rules.push(RuleFile {
            kind: RuleKind::AgentsMd,
            readers: RuleKind::AgentsMd.readers(),
            scope: Scope::Project,
            project: inv.rules[0].project.clone(),
            path: agents.clone(),
            bytes: 16,
            lines: 2,
            modified_ms: None,
            imports: Vec::new(),
            link_to: None,
            tokens: 0,
            reach: yardmaster_agents::config::RuleReach::default(),
        });
        inv.drift.push(Drift {
            project: inv.rules[0].project.clone(),
            left: claude.clone(),
            right: agents,
            state: DriftState::Different,
        });
        let plan = plan_drift_fix(&inv, &claude).unwrap();
        let shown = rule_preview(11, &plan, Path::new("/b"), None);
        assert_eq!(shown.title, "Fix drift: CLAUDE.md imports AGENTS.md");
        let Some(PreviewExtra::RuleEdit(view)) = shown.extra else {
            panic!("a drift fix has its own preview");
        };
        assert_eq!(view.change, "drift_fix");
        assert_eq!(view.headline, "CLAUDE.md becomes @AGENTS.md");
        assert_eq!(view.apply, "Replace with @AGENTS.md");
        assert_eq!(
            view.warning.as_deref(),
            Some("2 lines only in this file will stop loading (kept in the backup)")
        );
        std::fs::remove_dir_all(claude.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_restore_preview_is_an_edit_with_its_own_words() {
        let (path, inv) = rule_fixture("restore", RuleKind::ClaudeMd, "# Rules\nnow\n");
        let plan = plan_rule_edit(&inv, &path, "# Rules\nbefore\n").unwrap();
        let shown = rule_restore_preview(12, &plan, Path::new("/b"), None, 0);
        assert!(shown.title.starts_with("Restore CLAUDE.md from "));
        assert_eq!(shown.writes, 1);
        let Some(PreviewExtra::RuleEdit(view)) = shown.extra else {
            panic!("a restore has the rule-edit preview");
        };
        assert_eq!(view.change, "restore");
        assert_eq!(view.apply, "Restore CLAUDE.md");
        assert_eq!(view.headline, "1 added, 1 removed");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn backups_are_labelled_for_the_view() {
        use yardmaster_agents::write::rules::RuleBackup;
        assert_eq!(restore_change_label(0, 0), "Same as the file now");
        assert_eq!(restore_change_label(1, 0), "Restoring adds 1 line");
        assert_eq!(restore_change_label(0, 3), "Restoring removes 3 lines");
        assert_eq!(
            restore_change_label(2, 1),
            "Restoring adds 2 lines, removes 1"
        );
        let home = Some(Path::new("/h"));
        let none = rule_backups_payload(
            Path::new("/h/app/CLAUDE.md"),
            &[],
            Path::new("/h/data/rule-backups"),
            home,
        );
        assert_eq!(none.file, "~/app/CLAUDE.md");
        assert_eq!(none.folder, "~/data/rule-backups");
        assert!(none.rows.is_empty(), "{:?}", none.rows);
        assert!(none.note.starts_with("No backups yet"));
        let rows = [RuleBackup {
            name: "1700000000000-h_app_CLAUDE.md".into(),
            taken_ms: 1_700_000_000_000,
            bytes: 2_048,
            added: 0,
            removed: 0,
        }];
        let some = rule_backups_payload(
            Path::new("/h/app/CLAUDE.md"),
            &rows,
            Path::new("/h/data/rule-backups"),
            home,
        );
        assert_eq!(some.rows[0].name, "1700000000000-h_app_CLAUDE.md");
        assert!(some.rows[0].same);
        assert_eq!(some.rows[0].change, "Same as the file now");
        assert!(
            some.rows[0].taken.contains("2023"),
            "{}",
            some.rows[0].taken
        );
        let request: RuleRestoreRequest =
            serde_json::from_str(r#"{"path":"/h/CLAUDE.md","backup":"1-x"}"#).unwrap();
        assert_eq!(request.backup, "1-x");
    }

    #[test]
    fn counts_and_names_read_as_sentences() {
        assert_eq!(skill_size(1, 120), "1 file · 120 B");
        assert_eq!(short_commit("0123456789abcdef"), "0123456");
        assert_eq!(short_commit("abc"), "abc");
        assert_eq!(edit_headline(0, 0), "No changes");
        assert_eq!(edit_headline(2, 0), "2 added");
        assert_eq!(edit_headline(0, 1), "1 removed");
        assert_eq!(edit_headline(3, 1), "3 added, 1 removed");
        assert_eq!(lost_lines_warning(0), None);
        assert_eq!(
            lost_lines_warning(1).as_deref(),
            Some("1 line only in this file will stop loading (kept in the backup)")
        );
        assert_eq!(
            lost_lines_warning(12).as_deref(),
            Some("12 lines only in this file will stop loading (kept in the backup)")
        );
        assert_eq!(readers_label(&[]), "No agent loads it.");
        assert_eq!(
            readers_label(&[Agent::ClaudeCode]),
            "Loaded by Claude Code."
        );
        assert_eq!(
            readers_label(&[Agent::Codex, Agent::Cursor, Agent::OpenCode]),
            "Loaded by Codex, Cursor and OpenCode."
        );
    }

    #[test]
    fn diff_lines_keep_their_numbers() {
        let line = |tag, old, new, text: &str| DiffLine {
            tag,
            old,
            new,
            text: text.to_owned(),
        };
        let rows: Vec<DiffRowView> = [
            line(DiffTag::Context, Some(1), Some(1), "# Rules"),
            line(DiffTag::Remove, Some(2), None, "old"),
            line(DiffTag::Add, None, Some(2), "new"),
            line(DiffTag::Gap, None, None, ""),
        ]
        .iter()
        .map(diff_row)
        .collect();
        let tags: Vec<&str> = rows.iter().map(|r| r.tag).collect();
        assert_eq!(tags, ["context", "remove", "add", "gap"]);
        assert_eq!((rows[1].old, rows[1].new), (Some(2), None));
        assert_eq!((rows[2].old, rows[2].new), (None, Some(2)));
    }

    #[test]
    fn the_new_requests_deserialize() {
        let install: SkillInstallRequest =
            serde_json::from_str(r#"{"spec":"anthropics/skills/pdf"}"#).unwrap();
        assert_eq!(install.spec, "anthropics/skills/pdf");
        let edit: RuleEditRequest =
            serde_json::from_str(r##"{"path":"/h/CLAUDE.md","text":"# hi\n"}"##).unwrap();
        assert_eq!(edit.path, PathBuf::from("/h/CLAUDE.md"));
        assert_eq!(edit.text, "# hi\n");
        let path: RulePathRequest = serde_json::from_str(r#"{"path":"/h/CLAUDE.md"}"#).unwrap();
        assert_eq!(path.path, PathBuf::from("/h/CLAUDE.md"));
    }

    #[test]
    fn a_preview_serialises_its_extra_with_a_type_tag() {
        let mut shown = preview(1, "t", &[]);
        assert!(serde_json::to_value(&shown).unwrap()["extra"].is_null());
        shown.extra = Some(PreviewExtra::RuleEdit(RuleEditView {
            apply: "Save CLAUDE.md".into(),
            file: "~/CLAUDE.md".into(),
            project: None,
            readers: "Loaded by Claude Code.".into(),
            change: "edit",
            headline: "No changes".into(),
            warning: None,
            backup: "~/b".into(),
            added: 0,
            removed: 0,
            diff: Vec::new(),
        }));
        let json = serde_json::to_value(&shown).unwrap();
        assert_eq!(json["extra"]["type"], "rule_edit");
        assert_eq!(json["extra"]["apply"], "Save CLAUDE.md");
    }

    #[test]
    fn batch_skill_update_preview_serialises_with_type_tag() {
        let mut shown = preview(2, "Update 2 skills", &[]);
        shown.extra = Some(PreviewExtra::SkillUpdates(SkillUpdatesView {
            apply: "Update 2 skills".into(),
            backup: "~/Library/Application Support/yardmaster/skill-backups".into(),
            items: vec![SkillUpdateItemView {
                key: "0:~/.agents/skills:tdd".into(),
                kind: "write",
                detail: "1 changed".into(),
                view: SkillUpdateView {
                    name: "tdd".into(),
                    apply: "Update tdd".into(),
                    source: "mattpocock/skills/tdd".into(),
                    recorded_by: "Installed by Yardmaster".into(),
                    commits: "3f9a2c1 → 8b41d07".into(),
                    headline: "1 changed · 0 added · 0 removed · 2 unchanged".into(),
                    warning: None,
                    backup: "~/Library/Application Support/yardmaster/skill-backups".into(),
                    files: Vec::new(),
                    problems: Vec::new(),
                    diff: Vec::new(),
                },
            }],
        }));
        let json = serde_json::to_value(&shown).unwrap();
        assert_eq!(json["extra"]["type"], "skill_updates");
        assert_eq!(json["extra"]["apply"], "Update 2 skills");
        assert_eq!(json["extra"]["items"][0]["view"]["name"], "tdd");
    }
}
