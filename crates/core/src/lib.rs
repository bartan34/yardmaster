//! Core library for discovering, identifying, and safely stopping processes that
//! listen on local ports.
//!
//! This crate has no UI or framework dependencies. The CLI, the MCP server, and the
//! desktop app are all thin clients over the types and functions exposed here.
//!
//! # Example
//!
//! ```no_run
//! let snapshot = yardmaster_core::snapshot()?;
//! for entry in &snapshot.entries {
//!     println!("{} {} (pid {})", entry.port, entry.process_name, entry.pid);
//! }
//! # Ok::<(), yardmaster_core::Error>(())
//! ```

pub mod agent;
pub mod classify;
pub mod config;
pub mod discovery;
pub mod error;
pub mod free_port;
mod fsutil;
pub mod kill;
pub mod model;
pub mod process;
pub mod project;
pub mod redact;
pub mod verdict;

pub use agent::{Agent, AgentOwner, Confidence, Evidence, OrphanReason};
pub use classify::{Category, Classification};
pub use config::{
    port_key, Accent, AppSettings, Assistant, AutoClean, ClaudeLimitsSource, Config,
    CursorLimitsSource, HygieneScan, ImpactRange, KeychainAccess, LimitStyle, LimitWindows,
    LimitsRefresh, LimitsShow, McpSettings, MenuModule, MenuSlot, ResetStyle, SearchEngine,
    SlotStyle, SpotlightSettings, TextSize, TextWeight, Theme, TrayCount, TrayIcon,
};
pub use discovery::{snapshot, Discovery};
pub use error::{Error, Result};
pub use free_port::{PortProbe, StablePort};
pub use fsutil::set_aside;
pub use kill::{
    kill_safely, stop_process_safely, ChildOutcome, KillOptions, KillOutcome, KillReport,
    ProcessTarget, RefuseReason, StopReport,
};
pub use model::{BindScope, PortEntry, Protocol, Snapshot};
pub use process::{no_console_window, ProcessFacts, ProcessScanner, ProcessTable};
pub use project::framework::{Framework, FrameworkTag};
pub use project::git::{GitInfo, Head, WorktreeInfo};
pub use project::{ProjectInfo, ProjectKind};
pub use verdict::{Verdict, VerdictAction, VerdictContext, VerdictKind};
