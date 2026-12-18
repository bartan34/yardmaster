//! Read-only adapters for the files AI coding agents keep on this machine.
//!
//! Each vendor adapter maps *files → sessions*, [`transcript`] maps a session to what
//! was said (for [`search`] and [`export`]), and [`live`] maps *processes → the
//! sessions running now*, [`prompts`] and [`activity`] list what the user typed and what
//! the agents ran and changed across sessions, and [`usage`] adds up the tokens they used: where the transcripts live, how big they
//! are, which project and branch they belong to, and what they consumed. Adapters never
//! write, never touch credentials, and never make network calls. The crate has three
//! side effects: [`stop`], which ends sessions and sweeps [`leftovers`] through
//! `yardmaster_core::stop_process_safely`; [`prune`], the one path that moves agent
//! data (sessions, [`caches`], [`worktrees`]) out of where agents keep it (dry run first,
//! into an app-owned archive); and [`write`], the one path that changes what an agent
//! loads (MCP servers through the vendor's own CLI, skills as links into
//! `~/.agents/skills`, dry run first). [`ledger`] is Yardmaster's own record of the
//! tokens sessions used, written by the app only, so totals survive a deleted
//! transcript. Transcript formats are
//! internal to each vendor and change without notice, so parsers are tolerant: unknown
//! line types and fields are ignored, unparsable lines are counted, never fatal.
//!
//! # Example
//!
//! ```no_run
//! let scan = yardmaster_agents::scan_all();
//! for session in &scan.sessions {
//!     println!("{} {} {} bytes", session.agent.label(), session.id, session.bytes);
//! }
//! ```

pub mod activity;
pub mod antigravity;
pub mod caches;
pub mod checkout;
pub mod claude;
pub mod claude_limits;
pub mod codex;
pub mod codex_resets;
pub mod config;
pub mod cursor;
pub mod cursor_limits;
pub mod cursor_usage;
pub mod data_map;
pub mod error;
pub mod export;
pub mod focus;
mod fsutil;
pub mod gemini;
pub mod gemini_agy;
pub mod gemini_limits;
pub mod health;
pub mod hygiene;
mod jsonl;
pub mod kimi;
pub mod ledger;
pub mod leftovers;
pub mod live;
pub mod model;
pub mod opencode;
mod opencode_live;
pub mod owner;
pub mod paths;
pub mod pi;
pub mod price_detail;
pub mod pricing;
pub mod prompts;
pub mod prune;
pub mod quota;
pub mod qwen;
pub mod reclaim;
mod safe_storage;
pub mod search;
pub mod skill_search;
pub mod stop;
pub mod terminal;
pub mod transcript;
pub mod usage;
pub mod usage_detail;
pub mod vendor_archive;
pub mod worktrees;
pub mod write;

pub use antigravity::Antigravity;
pub use checkout::Worktree;
pub use claude::ClaudeCode;
pub use codex::Codex;
pub use config::{inventory, inventory_for, ConfigRoots, Inventory};
pub use cursor::Cursor;
pub use error::{Error, Result};
pub use export::{resume_command, session_markdown, ExportOptions};
pub use focus::{focus_session, FocusError, Focused};
pub use gemini::GeminiCli;
pub use kimi::KimiCode;
pub use ledger::{Ledger, LedgerEntry, LedgerWriter};
pub use leftovers::{Leftover, LeftoverReason};
pub use live::{Footprint, LiveScan, LiveScanner, LiveSession, LiveStatus};
pub use model::{
    LimitSource, RateLimits, RateWindow, ResetCredits, Scan, Session, TokenTotals, UsageSlot,
};
pub use opencode::OpenCode;
pub use pi::Pi;
pub use prune::{
    kinds_label, plan_prune, prune_safely, Archive, Batch, Group, ItemKind, PrunePlan,
    PruneRefusal, PruneReport, Roots, Scope, Selection,
};
pub use quota::{
    all_limits, announced_path, claude_limits, claude_limits_path, codex_limits, relay_claude,
    AgentLimits, Announced, QuotaAlert, RELAY_MAX_BYTES,
};
pub use qwen::QwenCode;
pub use search::{search, SearchHit, SearchOptions, SearchResult, Snippet};
pub use stop::{end_session, stop_leftover, sweep, EndRefused};
pub use terminal::{Terminal, TerminalKind};
pub use transcript::{Entry, Speaker};
pub use usage::{
    usage, usage_agent, usage_label, vendor_order, AgentTokens, DayUsage, GroupUsage, SessionUsage,
    UntrackedAgent, UsageOptions, UsageReport,
};
pub use vendor_archive::{vendor_archives, VendorArchive};

use yardmaster_core::Agent;

/// A vendor whose on-disk data this crate can read.
pub trait Vendor {
    /// Which agent this adapter reads.
    fn agent(&self) -> Agent;

    /// The vendor's data directory (for example `~/.claude`).
    fn root(&self) -> &std::path::Path;

    /// Every session found under [`Vendor::root`], newest first.
    ///
    /// A missing root is not an error: the vendor is simply not installed. Files that
    /// cannot be read are reported in [`Scan::notes`] and skipped.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the root exists but its session directory cannot be listed.
    fn sessions(&self) -> Result<Scan>;
}

/// Adapters for every supported vendor at their default locations (honouring
/// `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `GEMINI_CLI_HOME`, `XDG_DATA_HOME`,
/// `PI_CODING_AGENT_DIR`, `QWEN_HOME`, `QWEN_RUNTIME_DIR`, and `KIMI_CODE_HOME`). Empty
/// when no home directory is known.
#[must_use]
pub fn vendors() -> Vec<Box<dyn Vendor>> {
    let mut out: Vec<Box<dyn Vendor>> = Vec::new();
    if let Some(root) = paths::claude_root() {
        out.push(Box::new(ClaudeCode::at(root)));
    }
    if let Some(root) = paths::codex_root() {
        out.push(Box::new(Codex::at(root)));
    }
    if let Some(root) = paths::gemini_root() {
        out.push(Box::new(GeminiCli::at(root)));
    }
    if let Some(root) = paths::opencode_root() {
        out.push(Box::new(OpenCode::at(root)));
    }
    if let Some(root) = paths::cursor_root() {
        out.push(Box::new(Cursor::at(root)));
    }
    for root in paths::antigravity_session_roots() {
        out.push(Box::new(Antigravity::at(root)));
    }
    if let Some(root) = paths::pi_sessions_root() {
        out.push(Box::new(Pi::at(root)));
    }
    if let Some(root) = paths::qwen_runtime_root() {
        out.push(Box::new(QwenCode::at(root)));
    }
    if let Some(root) = paths::kimi_root() {
        out.push(Box::new(KimiCode::at(root)));
    }
    out
}

/// Scan every vendor from [`vendors`] and merge the results, newest first. A vendor
/// that fails to scan contributes a note instead of failing the whole scan.
#[must_use]
pub fn scan_all() -> Scan {
    let mut merged = Scan::default();
    for vendor in vendors() {
        match vendor.sessions() {
            Ok(scan) => merged.extend(scan),
            Err(err) => merged
                .notes
                .push(format!("{}: {err}", vendor.agent().label())),
        }
    }
    merged.sort_newest_first();
    merged.dedup_sessions();
    merged
}
