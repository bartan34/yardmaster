//! What an agent may stop through MCP.
//!
//! Agents get the strict path: protected processes are refused with no override, and a
//! server that another *live* agent session started is refused too, so two agents on one
//! machine never fight over the same port by killing each other's work. Anything that is
//! not a dev server (no project, no dev runtime) and that no agent started is refused as
//! well, so an agent cannot stop the user's other apps that happen to listen on a port.
//! A dev server the calling agent started itself, one whose session has ended, or one with
//! no known owner is fair game (the core still applies its own refusals: other users,
//! system PIDs).

use serde::{Deserialize, Serialize};
use yardmaster_core::{kill, AgentOwner, Category, Confidence, PortEntry};

/// Why `kill_port` will not proceed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Refusal {
    /// Matched the built-in or user protected list.
    Protected {
        /// Matched substring.
        matched: String,
    },
    /// Not a dev server and not started by an agent: one of the user's own apps.
    NotDevServer {
        /// Process name.
        process: String,
    },
    /// Another agent session is still running and owns this process.
    OtherAgentSession {
        /// Agent label, e.g. `Claude Code`.
        agent: String,
        /// Short session id when known.
        session_id: Option<String>,
    },
}

impl Refusal {
    /// One-line explanation for the tool result.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Protected { matched } => format!(
                "'{matched}' is a protected process (database, Docker, editor, or OS service); \
                 ask the user to stop it"
            ),
            Self::NotDevServer { process } => format!(
                "'{process}' is not a dev server and no agent started it; \
                 ask the user to stop it"
            ),
            Self::OtherAgentSession { agent, session_id } => {
                let session = session_id
                    .as_deref()
                    .map(|s| format!(" #{s}"))
                    .unwrap_or_default();
                format!(
                    "started by a different {agent} session{session} that is still running; \
                     ask the user before stopping another agent's server"
                )
            }
        }
    }
}

/// Check whether the calling agent (`me`) may stop `target`.
#[must_use]
pub fn check(
    target: &PortEntry,
    me: Option<&AgentOwner>,
    extra_protected: &[String],
) -> Option<Refusal> {
    if let Some(matched) = kill::protected_match(target, extra_protected) {
        return Some(Refusal::Protected { matched });
    }
    // Only a real agent attribution counts as an owner: an editor terminal or a launcher
    // that merely looks like one must not unlock a non-dev process.
    let agent_owner = target
        .agent
        .as_ref()
        .filter(|o| o.confidence == Confidence::Agent);
    let Some(owner) = agent_owner else {
        if target.classification.category == Category::Dev {
            return None;
        }
        return Some(Refusal::NotDevServer {
            process: target.process_name.clone(),
        });
    };
    // An ended session stays stoppable, which is the point of leftovers. Liveness is
    // `Some(false)` for a session known to be over; `None` (no pid, so every env-only
    // attribution once the agent is gone) keeps main's behaviour: not known to be dead.
    if owner.session_alive == Some(false) {
        return None;
    }
    if me.is_some_and(|me| owner.same_session(me)) {
        return None;
    }
    Some(Refusal::OtherAgentSession {
        agent: owner.agent.label(),
        session_id: owner.session_id.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use yardmaster_core::{Agent, BindScope, Category, Classification, Evidence, Protocol};

    fn entry(name: &str) -> PortEntry {
        PortEntry {
            port: 3000,
            protocol: Protocol::Tcp,
            bind_addrs: vec![],
            scope: BindScope::Loopback,
            pid: 42,
            parent_pid: None,
            process_name: name.into(),
            exe: None,
            cmdline: vec![],
            cwd: None,
            cwd_exists: true,
            started_at: None,
            cpu_percent: 0.0,
            memory_bytes: 0,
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

    fn owner(session_pid: u32, alive: bool) -> AgentOwner {
        AgentOwner {
            agent: Agent::ClaudeCode,
            confidence: Confidence::Agent,
            evidence: Evidence::Environment,
            session_id: Some(format!("s{session_pid}")),
            session_pid: Some(session_pid),
            session_alive: Some(alive),
            entrypoint: None,
        }
    }

    #[test]
    fn protected_is_refused_even_for_own_session() {
        let mut e = entry("postgres");
        e.agent = Some(owner(1, true));
        assert!(matches!(
            check(&e, Some(&owner(1, true)), &[]),
            Some(Refusal::Protected { .. })
        ));
        let mine = entry("node");
        assert!(matches!(
            check(&mine, None, &["node".into()]),
            Some(Refusal::Protected { .. })
        ));
    }

    #[test]
    fn own_live_session_is_allowed() {
        let mut e = entry("node");
        e.agent = Some(owner(7, true));
        assert_eq!(check(&e, Some(&owner(7, true)), &[]), None);
    }

    #[test]
    fn other_live_session_is_refused() {
        let mut e = entry("node");
        e.agent = Some(owner(7, true));
        let r = check(&e, Some(&owner(8, true)), &[]);
        assert!(matches!(r, Some(Refusal::OtherAgentSession { .. })));
        // A caller with no agent identity at all is also not the owner.
        assert!(check(&e, None, &[]).is_some());
    }

    #[test]
    fn ended_sessions_and_editor_terminals_are_fair_game() {
        let mut ended = entry("node");
        ended.agent = Some(owner(7, false));
        assert_eq!(check(&ended, None, &[]), None);

        let mut terminal = entry("node");
        let mut o = owner(7, true);
        o.confidence = Confidence::EditorTerminal;
        terminal.agent = Some(o);
        assert_eq!(check(&terminal, None, &[]), None);

        assert_eq!(check(&entry("node"), None, &[]), None);
    }

    #[test]
    fn an_app_that_is_not_a_dev_server_is_refused_unless_an_agent_started_it() {
        let mut app = entry("Spotify");
        app.classification.category = Category::Other;
        assert!(matches!(
            check(&app, None, &[]),
            Some(Refusal::NotDevServer { .. })
        ));

        // Started by the calling agent (or an ended session): its own work, allowed.
        app.agent = Some(owner(7, true));
        assert_eq!(check(&app, Some(&owner(7, true)), &[]), None);
        app.agent = Some(owner(7, false));
        assert_eq!(check(&app, None, &[]), None);
    }

    #[test]
    fn falls_back_to_session_id_when_pids_are_unknown() {
        let mut e = entry("node");
        let mut o = owner(7, true);
        o.session_pid = None;
        e.agent = Some(o.clone());
        let mut me = o;
        me.session_pid = None;
        assert_eq!(check(&e, Some(&me), &[]), None);
    }

    #[test]
    fn editor_terminal_non_dev_process_is_refused() {
        let mut app = entry("Spotify");
        app.classification.category = Category::Other;
        let mut o = owner(7, true);
        o.confidence = Confidence::EditorTerminal;
        app.agent = Some(o);
        assert!(matches!(
            check(&app, None, &[]),
            Some(Refusal::NotDevServer { .. })
        ));
    }

    #[test]
    fn unknown_session_liveness_fails_closed_for_other_callers() {
        let mut e = entry("node");
        let mut detached = owner(7, true);
        detached.session_alive = None;
        e.agent = Some(detached.clone());

        assert!(matches!(
            check(&e, Some(&owner(8, true)), &[]),
            Some(Refusal::OtherAgentSession { .. })
        ));
        assert!(matches!(
            check(&e, None, &[]),
            Some(Refusal::OtherAgentSession { .. })
        ));
        assert_eq!(check(&e, Some(&detached), &[]), None);
    }
}
