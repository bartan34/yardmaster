//! Compact, agent-friendly view of a [`PortEntry`].
//!
//! Agents pay per token, so this flattens the nested core types into one level of
//! plain fields and drops what an agent never needs (raw bind addresses, manifest deps).
//! Command lines arrive already redacted from the core.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use yardmaster_core::{BindScope, Category, Config, PortEntry, Protocol};

/// One listening socket and everything known about its owner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PortSummary {
    /// Bound port.
    pub port: u16,
    /// `tcp` or `udp`.
    pub protocol: String,
    /// Owning process id.
    pub pid: u32,
    /// Process name, e.g. `node`.
    pub process: String,
    /// Best short name: user label, project name, framework, or process name.
    pub title: String,
    /// Redacted command line joined with spaces.
    pub command: String,
    /// Working directory, when readable.
    pub cwd: Option<String>,
    /// False when the working directory has been deleted.
    pub cwd_exists: bool,
    /// Detected project name (`repo/package` inside monorepos).
    pub project: Option<String>,
    /// `Next.js 14` style framework label.
    pub framework: Option<String>,
    /// Git branch, or a short detached head.
    pub branch: Option<String>,
    /// Linked git worktree name, when the project runs from one.
    pub worktree: Option<String>,
    /// Agent or editor that started the process, e.g. `Claude Code`.
    pub agent: Option<String>,
    /// Short id of that agent session.
    pub agent_session_id: Option<String>,
    /// Whether that session is still running; `null` when unknown.
    pub agent_session_alive: Option<bool>,
    /// Why the process looks abandoned: `cwd deleted`, `agent session ended`, or
    /// `launcher gone` (weak hint).
    pub orphan: Option<String>,
    /// `loopback` (localhost only) or `network` (reachable from the LAN).
    pub scope: String,
    /// `dev`, `database`, `docker`, `editor`, `system`, or `other`.
    pub category: String,
    /// Databases, Docker, editors, and OS services: `kill_port` refuses these.
    pub protected: bool,
    /// Whether the tray app hides this row by default (system daemons, editor helpers).
    pub hidden_by_default: bool,
    /// Resident memory in whole megabytes.
    pub memory_mb: u64,
    /// Process start time as Unix seconds.
    pub started_at: Option<u64>,
    /// `http://localhost:<port>` when the port looks like a web server.
    pub url: Option<String>,
}

impl PortSummary {
    /// Flatten an entry, applying the user's label from `config`.
    #[must_use]
    pub fn from_entry(entry: &PortEntry, config: &Config) -> Self {
        let project = entry.project.as_ref();
        let git = project.and_then(|p| p.git.as_ref());
        let label = config.label(entry.protocol, entry.port);
        let is_web = entry.protocol == Protocol::Tcp
            && !entry.classification.helper_port
            && !matches!(
                entry.classification.category,
                Category::Database | Category::System
            );
        Self {
            port: entry.port,
            protocol: match entry.protocol {
                Protocol::Tcp => "tcp".into(),
                Protocol::Udp => "udp".into(),
            },
            pid: entry.pid,
            process: entry.process_name.clone(),
            title: label.map_or_else(|| entry.title().to_string(), str::to_string),
            command: entry.cmdline.join(" "),
            cwd: entry.cwd.as_ref().map(|p| p.display().to_string()),
            cwd_exists: entry.cwd_exists,
            project: project.map(|p| p.name.clone()),
            framework: project
                .and_then(|p| p.framework.as_ref())
                .map(yardmaster_core::FrameworkTag::display),
            branch: git.and_then(|g| g.branch()).map(str::to_string),
            worktree: git
                .and_then(|g| g.worktree.as_ref())
                .map(|w| w.name.clone()),
            agent: entry.agent.as_ref().map(|a| a.agent.label()),
            agent_session_id: entry.agent.as_ref().and_then(|a| a.session_id.clone()),
            agent_session_alive: entry.agent.as_ref().and_then(|a| a.session_alive),
            orphan: entry.orphan.map(|o| o.label().to_string()),
            scope: match entry.scope {
                BindScope::Loopback => "loopback".into(),
                BindScope::Network => "network".into(),
            },
            category: format!("{:?}", entry.classification.category).to_lowercase(),
            protected: yardmaster_core::kill::protected_match(entry, &config.protected).is_some(),
            hidden_by_default: entry.classification.hidden_by_default,
            memory_mb: entry.memory_bytes / (1 << 20),
            started_at: entry.started_at,
            url: is_web.then(|| format!("http://localhost:{}", entry.port)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yardmaster_core::Classification;

    fn entry() -> PortEntry {
        PortEntry {
            port: 3000,
            protocol: Protocol::Tcp,
            bind_addrs: vec!["::".parse().expect("ip")],
            scope: BindScope::Network,
            pid: 42,
            parent_pid: Some(1),
            process_name: "node".into(),
            exe: None,
            cmdline: vec!["next-server".into(), "(v14.2.3)".into()],
            cwd: Some("/tmp/x".into()),
            cwd_exists: true,
            started_at: Some(1),
            cpu_percent: 0.0,
            memory_bytes: 92_667_904,
            user: None,
            same_user: true,
            project: None,
            agent: None,
            orphan: None,
            classification: Classification {
                category: Category::Dev,
                hidden_by_default: false,
                helper_port: false,
                protected_by_default: false,
            },
        }
    }

    #[test]
    fn flattens_and_applies_labels() {
        let mut config = Config::default();
        config.set_label(Protocol::Tcp, 3000, Some("Blog"));
        let s = PortSummary::from_entry(&entry(), &config);
        assert_eq!(s.title, "Blog");
        assert_eq!(s.command, "next-server (v14.2.3)");
        assert_eq!(s.memory_mb, 88);
        assert_eq!(s.scope, "network");
        assert_eq!(s.category, "dev");
        assert_eq!(s.url.as_deref(), Some("http://localhost:3000"));
    }

    #[test]
    fn databases_get_no_url() {
        let mut e = entry();
        e.classification.category = Category::Database;
        let s = PortSummary::from_entry(&e, &Config::default());
        assert!(s.url.is_none());
        assert_eq!(s.category, "database");
    }

    #[test]
    fn protected_honors_user_configured_protected_names() {
        let e = entry();
        assert!(!PortSummary::from_entry(&e, &Config::default()).protected);
        let config = Config {
            protected: vec!["node".into()],
            ..Config::default()
        };
        assert!(PortSummary::from_entry(&e, &config).protected);
    }
}
