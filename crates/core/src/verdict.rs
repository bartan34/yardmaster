//! One structured answer to "I want to bind this port": what holds it now and what to do.
//!
//! An agent that hits `EADDRINUSE` otherwise has to guess whether to kill the holder,
//! reuse it, or pick another port. [`verdict`] looks the port up, bind-probes it when
//! nothing visible listens, and returns a [`Verdict`] with a [`VerdictKind`] (who holds
//! it), a [`VerdictAction`] (what to do), a sentence a model can act on, and a free
//! port to use instead when that is the advice. [`classify`] is the pure decision behind
//! it, so every branch is unit-tested without sockets.
//!
//! The verdict never stops anything. `stop_then_retry` only says it is safe to do so
//! through `kill_port` / `yardmaster kill`, which keep their own refusals.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::agent::{AgentOwner, Confidence, OrphanReason};
use crate::classify::Category;
use crate::free_port::{self, PortProbe};
use crate::kill;
use crate::model::{PortEntry, Snapshot};

/// How far above the requested port [`verdict`] looks first for an alternative.
const NEARBY: u16 = 100;

/// The answer for one port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    /// The port asked about.
    pub port: u16,
    /// Who holds it.
    pub kind: VerdictKind,
    /// What to do about it.
    pub action: VerdictAction,
    /// One or two sentences a model can act on.
    pub message: String,
    /// A free port to use instead; set when `action` is `use_another_port` or
    /// `stop_then_retry` and one was found.
    pub alternative: Option<u16>,
    /// The listener's pid when something listens.
    pub pid: Option<u32>,
    /// True when the listener runs in the caller's project (same project root, or its
    /// working directory is inside the caller's). False when unknown.
    pub same_project: bool,
}

/// Who holds the port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictKind {
    /// Nothing holds it; it can be bound.
    Free,
    /// Nothing visible listens, yet binding fails (another user's process, a reserved
    /// range).
    Unbindable,
    /// A server the calling agent's own session started.
    OwnSession,
    /// A server a different agent session started, and that session is still running.
    OtherLiveSession,
    /// A leftover: its agent session ended, or its working directory is gone.
    EndedSession,
    /// A database, Docker, an editor, an OS service, or a name on the user's list.
    Protected,
    /// A process that belongs to another user.
    OtherUser,
    /// Started outside any agent session, so presumably by the user.
    Human,
}

impl VerdictKind {
    /// The snake_case name used on the wire.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Unbindable => "unbindable",
            Self::OwnSession => "own_session",
            Self::OtherLiveSession => "other_live_session",
            Self::EndedSession => "ended_session",
            Self::Protected => "protected",
            Self::OtherUser => "other_user",
            Self::Human => "human",
        }
    }
}

/// What to do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictAction {
    /// Bind the port.
    Bind,
    /// The holder is the server you want; use it instead of starting another.
    Reuse,
    /// The holder is a leftover; stop it (gracefully, via `kill_port`), then bind.
    StopThenRetry,
    /// Leave the holder alone and bind a different port.
    UseAnotherPort,
}

impl VerdictAction {
    /// The snake_case name used on the wire.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bind => "bind",
            Self::Reuse => "reuse",
            Self::StopThenRetry => "stop_then_retry",
            Self::UseAnotherPort => "use_another_port",
        }
    }
}

/// What the verdict knows about the caller.
#[derive(Debug, Clone, Copy, Default)]
pub struct VerdictContext<'a> {
    /// The caller's agent session ([`crate::Discovery::self_owner`]), when known.
    pub me: Option<&'a AgentOwner>,
    /// The caller's working directory, when known.
    pub cwd: Option<&'a Path>,
    /// Extra protected names from the user's config (`Config.protected`).
    pub extra_protected: &'a [String],
}

/// The verdict for `port`: looks up the TCP listener in `snapshot`, bind-probes the port
/// when nothing visible listens, runs [`classify`], and finds an alternative when the
/// advice is to use another port or to stop the holder and retry.
///
/// The alternative is the first free port above `port` up to `port + 100` (capped at
/// 65535), else the first one in [`free_port::DEFAULT_RANGE`], else none. When one is
/// found the message ends with "Use port N instead."
///
/// A caller working directory that is a filesystem root, the home folder, or a folder
/// above it is ignored for the same-project test: it says nothing about a project.
#[must_use]
pub fn verdict(snapshot: &Snapshot, port: u16, ctx: &VerdictContext<'_>) -> Verdict {
    let listener = snapshot.tcp(port);
    let probe = listener.is_none().then(|| free_port::probe(port));
    let cwd = ctx.cwd.filter(|cwd| !too_broad(cwd, home_dir().as_deref()));
    let ctx = VerdictContext { cwd, ..*ctx };

    let mut verdict = classify(port, listener, probe.as_ref(), &ctx);
    if matches!(
        verdict.action,
        VerdictAction::UseAnotherPort | VerdictAction::StopThenRetry
    ) {
        verdict.alternative = alternative(snapshot, port);
        if let Some(alt) = verdict.alternative {
            let lead = if verdict.action == VerdictAction::StopThenRetry {
                "Or use"
            } else {
                "Use"
            };
            let _ = write!(verdict.message, " {lead} port {alt} instead.");
        }
    }
    verdict
}

/// The pure decision. `listener` is the TCP listener on `port` when one is visible;
/// `probe` is the bind probe and only matters when there is no listener (`None` counts
/// as free). No I/O, and `alternative` is left `None`; the message does not mention one.
///
/// Order (first match wins): nothing listens (free, or unbindable); another user's
/// process; a protected process; this caller's own session; another agent session that
/// is still running; a leftover (session ended, or working directory deleted); otherwise
/// a human's server.
#[must_use]
pub fn classify(
    port: u16,
    listener: Option<&PortEntry>,
    probe: Option<&PortProbe>,
    ctx: &VerdictContext<'_>,
) -> Verdict {
    let Some(entry) = listener else {
        return unheld(port, probe);
    };
    let same_project = same_project(entry, ctx.cwd);
    let name = format!("{} (pid {})", entry.process_name, entry.pid);
    let (kind, action, message) = decide(port, entry, &name, same_project, ctx);
    Verdict {
        port,
        kind,
        action,
        message,
        alternative: None,
        pid: Some(entry.pid),
        same_project,
    }
}

/// Nothing visible listens: free, or refusing a bind for a reason we cannot see.
fn unheld(port: u16, probe: Option<&PortProbe>) -> Verdict {
    let (kind, action, message) = match probe {
        None | Some(PortProbe::Free) => (
            VerdictKind::Free,
            VerdictAction::Bind,
            format!("Port {port} is free; bind it."),
        ),
        Some(PortProbe::Bound { error, hint }) => (
            VerdictKind::Unbindable,
            VerdictAction::UseAnotherPort,
            format!(
                "Port {port} cannot be bound although nothing visible listens on it \
                 ({error}); {hint}."
            ),
        ),
    };
    Verdict {
        port,
        kind,
        action,
        message,
        alternative: None,
        pid: None,
        same_project: false,
    }
}

/// Kind, action, and message for a visible listener.
fn decide(
    port: u16,
    entry: &PortEntry,
    name: &str,
    same_project: bool,
    ctx: &VerdictContext<'_>,
) -> (VerdictKind, VerdictAction, String) {
    if !entry.same_user {
        return (
            VerdictKind::OtherUser,
            VerdictAction::UseAnotherPort,
            format!(
                "Port {port} is held by {name}, which belongs to another user; you cannot stop it."
            ),
        );
    }
    if let Some(matched) = kill::protected_match(entry, ctx.extra_protected) {
        let what = match entry.classification.category {
            Category::Database => "database",
            Category::Docker => "Docker",
            Category::Editor => "editor",
            Category::System => "OS service",
            Category::Dev | Category::Other => "protected process",
        };
        return (
            VerdictKind::Protected,
            VerdictAction::UseAnotherPort,
            format!(
                "Port {port} is held by {name}, which is protected ({what}; matched \
                 '{matched}'); do not stop it."
            ),
        );
    }
    let owner = entry.agent.as_ref();
    if owner
        .zip(ctx.me)
        .is_some_and(|(owner, me)| owner.same_session(me))
    {
        return (
            VerdictKind::OwnSession,
            VerdictAction::Reuse,
            format!(
                "Port {port} is held by {name}, which your session started earlier; reuse it, \
                 or stop it with kill_port first if you need a fresh start."
            ),
        );
    }
    if let Some(owner) = owner.filter(|o| is_agent(o) && o.session_alive == Some(true)) {
        let session = owner
            .session_id
            .as_deref()
            .map(|s| format!(" #{s}"))
            .unwrap_or_default();
        return (
            VerdictKind::OtherLiveSession,
            VerdictAction::UseAnotherPort,
            format!(
                "Port {port} is held by {name}, started by a different {} session{session} \
                 that is still running; do not stop it.",
                owner.agent.label()
            ),
        );
    }
    if let Some(left) = left_running(entry) {
        return (
            VerdictKind::EndedSession,
            VerdictAction::StopThenRetry,
            format!(
                "Port {port} is held by {name}, {left}; safe to stop with kill_port, then bind."
            ),
        );
    }
    if same_project {
        return (
            VerdictKind::Human,
            VerdictAction::Reuse,
            format!(
                "Port {port} is held by {name}: a server for this project is already running, \
                 started outside an agent session; reuse it, and ask the user before stopping it."
            ),
        );
    }
    let project = entry
        .project
        .as_ref()
        .map(|p| format!(" for project {}", p.name))
        .unwrap_or_default();
    (
        VerdictKind::Human,
        VerdictAction::UseAnotherPort,
        format!(
            "Port {port} is held by {name}{project}, started outside an agent session; ask the \
             user before stopping it."
        ),
    )
}

/// An autonomous agent session (not an editor terminal) owns it.
fn is_agent(owner: &AgentOwner) -> bool {
    owner.confidence == Confidence::Agent
}

/// Why the listener is a leftover, as a clause for the message. Only an ended session or
/// a deleted working directory count; `LauncherGone` is a weak hint that the core never
/// acts on, so it does not make a server safe to stop.
fn left_running(entry: &PortEntry) -> Option<String> {
    if let Some(owner) = entry
        .agent
        .as_ref()
        .filter(|o| is_agent(o) && o.session_alive == Some(false))
    {
        return Some(format!(
            "left running by a {} session that has ended",
            owner.agent.label()
        ));
    }
    match entry.orphan? {
        OrphanReason::AgentSessionEnded => {
            Some("left running by an agent session that has ended".into())
        }
        OrphanReason::CwdDeleted => {
            Some("left running after its working directory was deleted".into())
        }
        OrphanReason::LauncherGone => None,
    }
}

/// Whether the listener runs in the caller's project.
///
/// True when the listener's project root is the caller's working directory or an
/// ancestor of it (the caller is somewhere inside that project), or when the listener's
/// own working directory is inside the caller's (the caller is at a monorepo root and
/// the server runs from a package below it). Comparison is by path components on the
/// paths as given, so no filesystem access. False when either side is unknown or the
/// path involved is a filesystem root.
fn same_project(entry: &PortEntry, cwd: Option<&Path>) -> bool {
    let Some(cwd) = cwd.filter(|c| c.parent().is_some()) else {
        return false;
    };
    let in_its_root = entry
        .project
        .as_ref()
        .is_some_and(|p| p.root.parent().is_some() && cwd.starts_with(&p.root));
    let below_cwd = entry.cwd.as_deref().is_some_and(|c| c.starts_with(cwd));
    in_its_root || below_cwd
}

/// A working directory that cannot identify a project: a filesystem root, the home
/// folder, or a folder that contains it.
fn too_broad(cwd: &Path, home: Option<&Path>) -> bool {
    cwd.parent().is_none() || home.is_some_and(|home| home.starts_with(cwd))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// A free port to suggest: near the requested one, else in the default range.
fn alternative(snapshot: &Snapshot, port: u16) -> Option<u16> {
    let nearby = port
        .checked_add(1)
        .and_then(|from| free_port::find(snapshot, from, port.saturating_add(NEARBY)).ok());
    nearby.or_else(|| {
        let (from, to) = free_port::DEFAULT_RANGE;
        free_port::find(snapshot, from, to).ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{Agent, Evidence};
    use crate::classify::Classification;
    use crate::free_port::test_support::{bind_listener, with_free_port};
    use crate::model::{BindScope, Protocol};
    use crate::project::{NameSource, ProjectInfo, ProjectKind};
    use std::net::TcpListener;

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

    fn owner(session_pid: u32, alive: Option<bool>) -> AgentOwner {
        AgentOwner {
            agent: Agent::ClaudeCode,
            confidence: Confidence::Agent,
            evidence: Evidence::Environment,
            session_id: Some(format!("s{session_pid}")),
            session_pid: Some(session_pid),
            session_alive: alive,
            entrypoint: None,
        }
    }

    fn project(name: &str, root: &str) -> ProjectInfo {
        ProjectInfo {
            name: name.into(),
            name_source: NameSource::Directory,
            root: PathBuf::from(root),
            manifest: None,
            kind: ProjectKind::Node,
            framework: None,
            git: None,
            workspace: None,
        }
    }

    fn run(e: &PortEntry, ctx: &VerdictContext<'_>) -> Verdict {
        classify(e.port, Some(e), None, ctx)
    }

    fn no_ctx() -> VerdictContext<'static> {
        VerdictContext::default()
    }

    #[test]
    fn a_free_port_is_bound() {
        for probe in [None, Some(PortProbe::Free)] {
            let v = classify(3000, None, probe.as_ref(), &no_ctx());
            assert_eq!(v.kind, VerdictKind::Free);
            assert_eq!(v.action, VerdictAction::Bind);
            assert_eq!(v.port, 3000);
            assert_eq!(v.pid, None);
            assert!(!v.same_project);
            assert!(v.message.contains("3000"), "{}", v.message);
        }
    }

    #[test]
    fn an_unbindable_port_with_no_listener_says_why() {
        let probe = PortProbe::Bound {
            error: "Address already in use (os error 48)".into(),
            hint: "a process owned by another user owns it".into(),
        };
        let v = classify(5432, None, Some(&probe), &no_ctx());
        assert_eq!(v.kind, VerdictKind::Unbindable);
        assert_eq!(v.action, VerdictAction::UseAnotherPort);
        assert!(v.message.contains("5432"));
        assert!(v.message.contains("Address already in use"));
        assert!(v.message.contains("another user"));
        assert_eq!(v.alternative, None);
    }

    #[test]
    fn another_users_process_is_never_touched() {
        let mut e = entry("node");
        e.same_user = false;
        // Even a protected-looking name is reported as the other user's.
        let mut db = entry("postgres");
        db.same_user = false;
        for e in [e, db] {
            let v = run(&e, &no_ctx());
            assert_eq!(v.kind, VerdictKind::OtherUser);
            assert_eq!(v.action, VerdictAction::UseAnotherPort);
            assert_eq!(v.pid, Some(42));
            assert!(v.message.contains("another user"));
        }
    }

    #[test]
    fn protected_processes_are_named_by_what_they_are() {
        let cases = [
            ("postgres", Category::Database, "database"),
            ("com.docker.backend", Category::Docker, "Docker"),
            ("Code Helper", Category::Editor, "editor"),
            ("launchd", Category::System, "OS service"),
        ];
        for (name, category, what) in cases {
            let mut e = entry(name);
            e.classification.category = category;
            let v = run(&e, &no_ctx());
            assert_eq!(v.kind, VerdictKind::Protected, "{name}");
            assert_eq!(v.action, VerdictAction::UseAnotherPort);
            assert!(v.message.contains(what), "{}", v.message);
            assert!(v.message.contains("matched '"), "{}", v.message);
        }
    }

    #[test]
    fn the_users_own_protected_names_count() {
        let extra = vec!["my-gateway".to_string()];
        let ctx = VerdictContext {
            extra_protected: &extra,
            ..VerdictContext::default()
        };
        let v = run(&entry("my-gateway"), &ctx);
        assert_eq!(v.kind, VerdictKind::Protected);
        assert!(v.message.contains("my-gateway"));
        assert_eq!(
            run(&entry("my-gateway"), &no_ctx()).kind,
            VerdictKind::Human
        );
    }

    #[test]
    fn protected_beats_the_callers_own_session() {
        let mut e = entry("redis-server");
        e.agent = Some(owner(7, Some(true)));
        let me = owner(7, Some(true));
        let ctx = VerdictContext {
            me: Some(&me),
            ..VerdictContext::default()
        };
        assert_eq!(run(&e, &ctx).kind, VerdictKind::Protected);
    }

    #[test]
    fn the_callers_own_session_reuses_its_server() {
        let mut e = entry("node");
        e.agent = Some(owner(7, Some(true)));
        let me = owner(7, Some(true));
        let ctx = VerdictContext {
            me: Some(&me),
            ..VerdictContext::default()
        };
        let v = run(&e, &ctx);
        assert_eq!(v.kind, VerdictKind::OwnSession);
        assert_eq!(v.action, VerdictAction::Reuse);
        assert!(v.message.contains("your session"));
        assert!(v.message.contains("kill_port"));
    }

    #[test]
    fn another_live_agent_session_is_off_limits() {
        let mut e = entry("node");
        e.agent = Some(owner(7, Some(true)));
        let me = owner(8, Some(true));
        for ctx in [
            VerdictContext {
                me: Some(&me),
                ..VerdictContext::default()
            },
            // A caller with no agent identity is not the owner either.
            no_ctx(),
        ] {
            let v = run(&e, &ctx);
            assert_eq!(v.kind, VerdictKind::OtherLiveSession);
            assert_eq!(v.action, VerdictAction::UseAnotherPort);
            assert!(v.message.contains("Claude Code"));
            assert!(v.message.contains("#s7"));
            assert!(v.message.contains("do not stop"));
        }
    }

    #[test]
    fn a_leftover_of_an_ended_session_can_be_stopped() {
        let mut e = entry("node");
        e.agent = Some(owner(7, Some(false)));
        let v = run(&e, &no_ctx());
        assert_eq!(v.kind, VerdictKind::EndedSession);
        assert_eq!(v.action, VerdictAction::StopThenRetry);
        assert!(v.message.contains("Claude Code session that has ended"));
        assert!(v.message.contains("kill_port"));

        // An orphan hint without a known owner counts too.
        for (reason, text) in [
            (
                OrphanReason::AgentSessionEnded,
                "agent session that has ended",
            ),
            (OrphanReason::CwdDeleted, "working directory was deleted"),
        ] {
            let mut orphan = entry("node");
            orphan.orphan = Some(reason);
            let v = run(&orphan, &no_ctx());
            assert_eq!(v.kind, VerdictKind::EndedSession, "{reason:?}");
            assert_eq!(v.action, VerdictAction::StopThenRetry);
            assert!(v.message.contains(text), "{}", v.message);
        }
    }

    #[test]
    fn a_live_owner_wins_over_an_orphan_hint() {
        let mut e = entry("node");
        e.agent = Some(owner(7, Some(true)));
        e.orphan = Some(OrphanReason::CwdDeleted);
        assert_eq!(run(&e, &no_ctx()).kind, VerdictKind::OtherLiveSession);
    }

    #[test]
    fn the_weak_launcher_gone_hint_does_not_license_a_stop() {
        let mut e = entry("node");
        e.orphan = Some(OrphanReason::LauncherGone);
        let v = run(&e, &no_ctx());
        assert_eq!(v.kind, VerdictKind::Human);
        assert_eq!(v.action, VerdictAction::UseAnotherPort);
    }

    #[test]
    fn an_unknown_or_terminal_owner_is_a_humans_server() {
        let mut unknown = entry("node");
        unknown.agent = Some(owner(7, None));
        let mut terminal = entry("node");
        let mut o = owner(7, Some(true));
        o.confidence = Confidence::EditorTerminal;
        terminal.agent = Some(o);
        for e in [unknown, terminal, entry("node")] {
            let v = run(&e, &no_ctx());
            assert_eq!(v.kind, VerdictKind::Human);
            assert_eq!(v.action, VerdictAction::UseAnotherPort);
            assert!(!v.same_project);
            assert!(v.message.contains("ask the user"));
        }
    }

    #[test]
    fn a_humans_server_in_this_project_is_reused() {
        let mut e = entry("node");
        e.project = Some(project("shop", "/work/shop"));
        e.cwd = Some("/work/shop".into());
        let cwd = Path::new("/work/shop/src");
        let ctx = VerdictContext {
            cwd: Some(cwd),
            ..VerdictContext::default()
        };
        let v = run(&e, &ctx);
        assert_eq!(v.kind, VerdictKind::Human);
        assert_eq!(v.action, VerdictAction::Reuse);
        assert!(v.same_project);
        assert!(v.message.contains("reuse it"));
        assert!(v.message.contains("ask the user before stopping"));

        // The same server seen from another project is somebody else's.
        let other = VerdictContext {
            cwd: Some(Path::new("/work/blog")),
            ..VerdictContext::default()
        };
        let v = run(&e, &other);
        assert_eq!(v.action, VerdictAction::UseAnotherPort);
        assert!(!v.same_project);
        assert!(v.message.contains("project shop"));
    }

    #[test]
    fn same_project_rules() {
        let mut e = entry("node");
        e.project = Some(project("api", "/work/mono/packages/api"));
        e.cwd = Some("/work/mono/packages/api".into());

        // The caller is at the project root, or anywhere inside it.
        assert!(same_project(&e, Some(Path::new("/work/mono/packages/api"))));
        assert!(same_project(
            &e,
            Some(Path::new("/work/mono/packages/api/src/lib"))
        ));
        // The caller is at the monorepo root: the server's cwd is inside it.
        assert!(same_project(&e, Some(Path::new("/work/mono"))));
        // A sibling package, a lookalike prefix, and unrelated folders are not.
        assert!(!same_project(
            &e,
            Some(Path::new("/work/mono/packages/web"))
        ));
        assert!(!same_project(
            &e,
            Some(Path::new("/work/mono/packages/api-old"))
        ));
        assert!(!same_project(&e, Some(Path::new("/elsewhere"))));
        // Unknown on either side is false.
        assert!(!same_project(&e, None));
        let mut bare = entry("node");
        assert!(!same_project(&bare, Some(Path::new("/work/mono"))));
        // Only the listener's cwd is known: inside the caller's cwd is enough.
        bare.cwd = Some("/work/mono/packages/api".into());
        assert!(same_project(&bare, Some(Path::new("/work/mono"))));
        assert!(!same_project(&bare, Some(Path::new("/work/other"))));
    }

    #[test]
    fn a_filesystem_root_never_makes_a_project() {
        let mut e = entry("node");
        e.project = Some(project("root", "/"));
        assert!(!same_project(&e, Some(Path::new("/work/app"))));
        // A caller sitting at `/` contains every listener's cwd, which means nothing.
        e.cwd = Some("/work/app".into());
        assert!(!same_project(&e, Some(Path::new("/"))));
    }

    #[test]
    fn broad_working_directories_are_ignored() {
        let home = Path::new("/Users/me");
        assert!(too_broad(Path::new("/"), Some(home)));
        assert!(too_broad(Path::new("/Users"), Some(home)));
        assert!(too_broad(Path::new("/Users/me"), Some(home)));
        assert!(!too_broad(Path::new("/Users/me/code/app"), Some(home)));
        assert!(!too_broad(Path::new("/Users/me2"), Some(home)));
        assert!(!too_broad(Path::new("/work/app"), None));
        assert!(too_broad(Path::new("/"), None));
    }

    #[test]
    fn same_session_compares_pids_then_ids() {
        let a = owner(7, Some(true));
        assert!(a.same_session(&owner(7, Some(false))));
        assert!(!a.same_session(&owner(8, Some(true))));

        // Equal ids do not override different pids.
        let mut b = owner(8, Some(true));
        b.session_id = a.session_id.clone();
        assert!(!a.same_session(&b));

        // Without a pid on one side, the ids decide.
        let mut no_pid = owner(8, Some(true));
        no_pid.session_pid = None;
        no_pid.session_id = a.session_id.clone();
        assert!(a.same_session(&no_pid));
        no_pid.session_id = Some("other".into());
        assert!(!a.same_session(&no_pid));

        // Two unknown sessions are not the same session.
        let mut unknown_a = owner(1, None);
        unknown_a.session_pid = None;
        unknown_a.session_id = None;
        let unknown_b = unknown_a.clone();
        assert!(!unknown_a.same_session(&unknown_b));
        let mut half = unknown_a.clone();
        half.session_id = Some("s1".into());
        assert!(!half.same_session(&unknown_a));
    }

    #[test]
    fn kinds_and_actions_serialise_snake_case() {
        let kinds = [
            VerdictKind::Free,
            VerdictKind::Unbindable,
            VerdictKind::OwnSession,
            VerdictKind::OtherLiveSession,
            VerdictKind::EndedSession,
            VerdictKind::Protected,
            VerdictKind::OtherUser,
            VerdictKind::Human,
        ];
        for kind in kinds {
            assert_eq!(serde_json::to_value(kind).ok(), Some(kind.as_str().into()));
        }
        let actions = [
            VerdictAction::Bind,
            VerdictAction::Reuse,
            VerdictAction::StopThenRetry,
            VerdictAction::UseAnotherPort,
        ];
        for action in actions {
            assert_eq!(
                serde_json::to_value(action).ok(),
                Some(action.as_str().into())
            );
        }
    }

    /// A real listener on a port of its own, with 100 ports above it left alone.
    fn held_listener() -> (TcpListener, u16) {
        let listener = bind_listener();
        let port = listener.local_addr().expect("addr").port();
        (listener, port)
    }

    fn empty_snapshot() -> Snapshot {
        Snapshot {
            taken_at_ms: 0,
            entries: Vec::new(),
            notes: Vec::new(),
        }
    }

    #[test]
    fn verdict_on_a_free_port_binds_without_an_alternative() {
        // Retried: a sibling test's probe can hold a port for a moment after it is closed,
        // and then `verdict` sees it as bound.
        let v = with_free_port(|port| {
            let v = verdict(&empty_snapshot(), port, &no_ctx());
            (v.kind == VerdictKind::Free).then_some(v)
        });
        assert_eq!(v.kind, VerdictKind::Free);
        assert_eq!(v.action, VerdictAction::Bind);
        assert_eq!(v.alternative, None);
        assert!(!v.message.contains("instead"));
    }

    #[test]
    fn verdict_on_an_unlisted_but_bound_port_is_unbindable_with_an_alternative() {
        // Held for real, but the snapshot does not know about it: the probe catches it.
        let (_held, port) = held_listener();
        let v = verdict(&empty_snapshot(), port, &no_ctx());
        assert_eq!(v.kind, VerdictKind::Unbindable);
        assert_eq!(v.action, VerdictAction::UseAnotherPort);
        let alt = v.alternative.expect("an alternative");
        assert_ne!(alt, port);
        assert!(v.message.ends_with(&format!("Use port {alt} instead.")));
    }

    #[test]
    fn verdict_suggests_a_free_port_nearby_for_use_another_port() {
        let (_held, port) = held_listener();
        let mut e = entry("node");
        e.port = port;
        let snapshot = Snapshot {
            entries: vec![e],
            ..empty_snapshot()
        };
        let v = verdict(&snapshot, port, &no_ctx());
        assert_eq!(v.kind, VerdictKind::Human);
        assert_eq!(v.action, VerdictAction::UseAnotherPort);
        assert_eq!(v.pid, Some(42));
        let alt = v.alternative.expect("an alternative");
        assert_ne!(alt, port);
        assert!(alt > port, "nearby ports come first");
        assert!(alt <= port.saturating_add(NEARBY));
        assert!(v.message.ends_with(&format!(" Use port {alt} instead.")));
    }

    #[test]
    fn verdict_offers_stop_then_retry_with_a_fallback_port() {
        let (_held, port) = held_listener();
        let mut e = entry("node");
        e.port = port;
        e.orphan = Some(OrphanReason::AgentSessionEnded);
        let snapshot = Snapshot {
            entries: vec![e],
            ..empty_snapshot()
        };
        let v = verdict(&snapshot, port, &no_ctx());
        assert_eq!(v.kind, VerdictKind::EndedSession);
        assert_eq!(v.action, VerdictAction::StopThenRetry);
        let alt = v.alternative.expect("an alternative");
        assert!(v
            .message
            .contains("safe to stop with kill_port, then bind."));
        assert!(v.message.ends_with(&format!(" Or use port {alt} instead.")));
    }

    #[test]
    fn verdict_adds_no_alternative_to_reuse() {
        let (_held, port) = held_listener();
        let mut e = entry("node");
        e.port = port;
        e.agent = Some(owner(7, Some(true)));
        let me = owner(7, Some(true));
        let ctx = VerdictContext {
            me: Some(&me),
            ..VerdictContext::default()
        };
        let snapshot = Snapshot {
            entries: vec![e],
            ..empty_snapshot()
        };
        let v = verdict(&snapshot, port, &ctx);
        assert_eq!(v.kind, VerdictKind::OwnSession);
        assert_eq!(v.alternative, None);
        assert!(!v.message.contains("instead"));
    }
}
