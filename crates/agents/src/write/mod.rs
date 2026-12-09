//! Write: the only place Yardmaster changes what an agent loads.
//!
//! Vendor files stay read-only for every other module. The policy, in full:
//!
//! - **Configuration changes go through the vendor's own CLI**: `claude mcp add`,
//!   `codex mcp add`, `opencode mcp add`. Yardmaster never edits `~/.claude.json`,
//!   `config.toml`, or `opencode.json` itself, so each tool keeps its own locking,
//!   backups, and format. An agent without such a command (Cursor) is refused with a
//!   pointer to where the user can add it by hand.
//! - **Skills are shared only as symbolic links into `~/.agents/skills`**. A link is
//!   created where nothing exists and removed only when it is a link into that folder;
//!   a real folder is never replaced, copied over, or removed.
//! - **One vendor setting is edited directly**: Claude Code's `statusLine.command` in
//!   its user `settings.json` ([`statusline`]), because Claude Code has no command
//!   for it and hands its plan limits only to that command. Only that one value (or
//!   member) changes, with a diff preview, a backup, and an undo.
//! - **Permission settings are edited directly** ([`permissions`]), because neither
//!   agent has a command for them: Claude Code's `permissions.allow/ask/deny/defaultMode`
//!   in a `settings.json` / `settings.local.json` the inventory found, and Codex's
//!   top-level `approval_policy` / `sandbox_mode` in `config.toml`. Only that one value
//!   changes, with a diff preview, a backup, and a read-back; the modes that turn every
//!   check off (`bypassPermissions`, `danger-full-access`) are never written.
//! - **One server is ever removed: Yardmaster's own** ([`connect`]). Connecting adds
//!   it like a copy; disconnecting runs the vendor's own `mcp remove`, only for an
//!   entry that starts Yardmaster ([`connect::is_self_entry`]), and is refused for
//!   agents without that command.
//! - **Transcripts are never edited.**
//!
//! Every change is a dry run first ([`mcp::plan_mcp_copy`], [`skills::plan_skill_links`],
//! [`skills::plan_skill_unlinks`]): a plan cannot be built any other way, and applying
//! it re-checks each step against the disk, performs it, and verifies the result by
//! reading the files again. Credentials never pass through: a server whose entry
//! carries environment values, headers, or anything that looks like a credential is
//! refused, so no secret ends up on a command line.

use std::path::Path;

use serde::Serialize;
use yardmaster_core::Agent;

pub(crate) mod cli;
pub mod connect;
pub mod install;
pub mod mcp;
pub mod permissions;
pub mod rules;
pub mod skills;
pub mod statusline;
mod tx;
pub mod update;

pub use connect::{
    apply_mcp_disconnect, is_self_entry, plan_mcp_connect, plan_mcp_disconnect, self_status,
    McpRemovePlan, SelfCommand, SelfConnection, SelfState, MCP_FLAG, SELF_SERVER_NAME,
};
pub use install::{
    apply_skill_install, parse_skill_source, plan_skill_install, SkillFile, SkillInstallPlan,
    SkillSource,
};
pub use mcp::{apply_mcp_copy, plan_mcp_copy, McpCopyPlan, McpPick};
pub use permissions::{
    apply_permission_edit, plan_permission_edit, PermissionEdit, PermissionPlan,
};
pub use rules::{
    apply_rule_edit, plan_drift_fix, plan_rule_edit, read_rule, rule_backup_dir, DiffLine, DiffTag,
    RuleChange, RuleEditPlan,
};
pub use skills::{apply_skill_links, plan_skill_links, plan_skill_unlinks, SkillLinkPlan};
pub use statusline::{
    apply_statusline, plan_statusline_relay, plan_statusline_unrelay, relay_command,
    statusline_relayed, StatusLineChange, StatusLinePlan,
};
pub use update::{
    apply_skill_update, apply_skill_updates, check_skill_updates, plan_skill_update,
    plan_skill_updates, skill_backup_dir, skill_origins, OriginKind, SkillOrigin, SkillUpdateCheck,
    SkillUpdatePlan, SkillUpdatesPlan, UpdateState,
};

/// What a dry run will do for one agent and one item (a server or a skill).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Planned {
    /// The agent whose configuration changes.
    pub agent: Agent,
    /// The server or skill name.
    pub item: String,
    /// Whether this step writes, has nothing to do, or is refused.
    pub kind: PlanKind,
    /// For a write: the exact command or link. Otherwise: why not.
    pub detail: String,
}

/// The three outcomes of planning one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanKind {
    /// Applying the plan performs this step.
    Write,
    /// Already the way it should be.
    Skip,
    /// Not possible or not allowed; `detail` says why and what to do instead.
    Refuse,
}

/// What applying one step did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Applied {
    /// The agent whose configuration was changed (or not).
    pub agent: Agent,
    /// The server or skill name.
    pub item: String,
    /// What happened.
    pub outcome: Outcome,
    /// What was written, or why not.
    pub detail: String,
}

/// The outcome of one applied step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Written and verified on disk.
    Done,
    /// Nothing to do (planned so, or already done by the time it ran).
    Skipped,
    /// Refused in the dry run, or by the re-check before writing.
    Refused,
    /// Attempted and not verified: the command failed, or the result is not on disk.
    Failed,
}

/// The result of applying a plan, one row per planned step.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct WriteReport {
    /// Every step, in plan order.
    pub results: Vec<Applied>,
}

impl WriteReport {
    /// Steps written and verified.
    #[must_use]
    pub fn done(&self) -> usize {
        self.count(Outcome::Done)
    }

    /// Steps attempted and not verified.
    #[must_use]
    pub fn failed(&self) -> usize {
        self.count(Outcome::Failed)
    }

    fn count(&self, outcome: Outcome) -> usize {
        self.results.iter().filter(|r| r.outcome == outcome).count()
    }
}

impl Planned {
    fn new(agent: &Agent, item: &str, kind: PlanKind, detail: impl Into<String>) -> Self {
        Self {
            agent: agent.clone(),
            item: item.to_owned(),
            kind,
            detail: detail.into(),
        }
    }

    /// The report row for a step that was not written.
    fn carried(&self) -> Applied {
        let outcome = match self.kind {
            PlanKind::Skip => Outcome::Skipped,
            PlanKind::Refuse | PlanKind::Write => Outcome::Refused,
        };
        self.applied(outcome, self.detail.clone())
    }

    fn applied(&self, outcome: Outcome, detail: impl Into<String>) -> Applied {
        Applied {
            agent: self.agent.clone(),
            item: self.item.clone(),
            outcome,
            detail: detail.into(),
        }
    }
}

/// The directory exists (following links).
fn is_dir(path: Option<&Path>) -> bool {
    path.is_some_and(Path::is_dir)
}
