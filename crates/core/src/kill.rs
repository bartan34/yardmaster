//! The single process-termination path.
//!
//! Every client (CLI, MCP, app) terminates through [`kill_safely`] (a port's owner) or
//! [`stop_process_safely`] (a process found some other way, such as an agent session or
//! its leftovers). Both run the same engine, which refuses
//! dangerous targets, re-checks the process identity so a recycled PID is never
//! signalled, sends the graceful signal to the process and its descendants, polls with
//! exponential backoff, verifies against the socket table, and only then escalates.
//! Adapted from fkill (MIT, backoff), runhq `ports.rs` (MIT, verify by re-reading
//! listeners), PortNanny `ProcessKiller.swift` (MIT, identity check and no silent
//! escalation), and portiye `ports.rs` (MIT, tree ordering).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

use crate::error::{Error, Result};
use crate::model::{PortEntry, Protocol};
use crate::process::{ProcessFacts, ProcessTable};

/// Process names / executable substrings that need an explicit override to kill.
/// Union of portiye `risk.ts`, PortNanny `KnownEditors.swift`, and portman (all MIT).
pub const PROTECTED_SUBSTRINGS: &[&str] = &[
    "postgres",
    "mysqld",
    "mariadb",
    "mongod",
    "redis",
    "memcached",
    "elasticsearch",
    "rabbitmq",
    "clickhouse",
    "docker",
    "com.docker",
    "containerd",
    "colima",
    "podman",
    "qemu",
    "vboxheadless",
    "vmware",
    "launchd",
    "systemd",
    "kernel_task",
    "windowserver",
    "mdnsresponder",
    "rapportd",
    "sharingd",
    "airplay",
    "controlcenter",
    "sshd",
    "coreaudiod",
    "loginwindow",
    "svchost",
    "lsass",
    "csrss",
    "wininit",
    "winlogon",
    "code helper",
    "cursor",
    "windsurf",
    "zed",
    "fleet",
    "xcode",
    "intellij",
    "idea",
    "pycharm",
    "webstorm",
    "phpstorm",
    "goland",
    "rider",
    "clion",
    "android studio",
    "sublime text",
    "electron",
];

/// Supervisors that restart their child; killing the child alone is pointless.
const SUPERVISOR_HINTS: &[(&str, &str)] = &[
    (
        "nodemon",
        "nodemon restarts the child; stop nodemon instead",
    ),
    ("pm2", "managed by pm2; use `pm2 stop <name>`"),
    ("--reload", "dev server in reload mode; stop the parent"),
    ("--watch", "watch mode; stop the parent"),
    ("cargo-watch", "cargo watch restarts the child"),
    ("cargo watch", "cargo watch restarts the child"),
    ("watchexec", "watchexec restarts the child"),
    ("supervisord", "managed by supervisord"),
    ("forever", "managed by forever"),
];

/// Options for [`kill_safely`].
#[derive(Debug, Clone)]
pub struct KillOptions {
    /// Time allowed after the graceful signal before escalating.
    pub grace: Duration,
    /// Send the forceful signal when the grace period expires.
    pub force_after_grace: bool,
    /// Also terminate descendants found in one process-tree snapshot.
    pub kill_tree: bool,
    /// Override the protected list (self, PID ≤ 1, and other users are still refused).
    pub allow_protected: bool,
    /// Extra protected substrings from user configuration.
    pub protected: Vec<String>,
}

impl Default for KillOptions {
    fn default() -> Self {
        Self {
            grace: Duration::from_secs(3),
            force_after_grace: true,
            kill_tree: true,
            allow_protected: false,
            protected: Vec::new(),
        }
    }
}

/// Result state for one process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum KillOutcome {
    /// Nothing was signalled; the process had already exited.
    AlreadyGone,
    /// Refused before any signal was sent.
    Refused {
        /// Why.
        reason: RefuseReason,
    },
    /// Exited within the grace period after the graceful signal.
    Terminated,
    /// Needed the forceful signal.
    Forced,
    /// Still alive after every stage the caller allowed.
    StillRunning,
    /// The OS refused the signal (EPERM / access denied).
    PermissionDenied,
}

/// Why a kill was refused without sending anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum RefuseReason {
    /// Matched the protected list.
    Protected {
        /// The substring that matched.
        matched: String,
    },
    /// The target is this very process.
    OwnProcess,
    /// PID 0 or 1.
    SystemPid,
    /// Owned by another user.
    OtherUser,
    /// The PID now belongs to a different process than the one in the snapshot.
    IdentityMismatch {
        /// Name recorded in the snapshot.
        expected: String,
        /// Name found now.
        actual: String,
    },
}

impl RefuseReason {
    /// Human-readable sentence fragment, e.g. `protected process matching 'postgres'`.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Protected { matched } => format!("protected process matching '{matched}'"),
            Self::OwnProcess => "that is yardmaster itself".into(),
            Self::SystemPid => "system process".into(),
            Self::OtherUser => "owned by another user".into(),
            Self::IdentityMismatch { expected, actual } => {
                format!("pid now belongs to '{actual}', expected '{expected}'")
            }
        }
    }
}

/// Outcome for one descendant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChildOutcome {
    /// Child PID.
    pub pid: u32,
    /// Child process name.
    pub name: String,
    /// What happened to it.
    pub outcome: KillOutcome,
}

/// Full report of a [`kill_safely`] call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KillReport {
    /// Target port.
    pub port: u16,
    /// Target protocol.
    pub protocol: Protocol,
    /// Target PID.
    pub pid: u32,
    /// Target process name.
    pub process_name: String,
    /// Outcome for the main process.
    pub outcome: KillOutcome,
    /// Outcomes for descendants (empty when `kill_tree` is off).
    pub children: Vec<ChildOutcome>,
    /// The socket table no longer lists the port for any target PID.
    pub port_free: bool,
    /// A supervisor that may restart the process was detected in its ancestry.
    pub supervisor_hint: Option<String>,
    /// Wall-clock time spent.
    pub elapsed_ms: u64,
}

/// Which protected substring, if any, matches the target.
#[must_use]
pub fn protected_match(entry: &PortEntry, extra: &[String]) -> Option<String> {
    protected_in(&entry.process_name, entry.exe.as_deref(), extra)
}

fn protected_in(name: &str, exe: Option<&Path>, extra: &[String]) -> Option<String> {
    let name = name.to_ascii_lowercase();
    let exe = exe
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    PROTECTED_SUBSTRINGS
        .iter()
        .map(|s| (*s).to_owned())
        .chain(
            extra
                .iter()
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_ascii_lowercase()),
        )
        .find(|s| name.contains(s.as_str()) || exe.contains(s.as_str()))
}

/// A process to stop, recorded with enough identity that a recycled PID is refused.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessTarget {
    /// Process ID.
    pub pid: u32,
    /// Kernel process name when the target was seen; empty skips the name check.
    pub name: String,
    /// Executable path, for the protected-list match.
    pub exe: Option<PathBuf>,
    /// Unix start time in seconds when the target was seen.
    pub started_at: Option<u64>,
    /// Owned by the user running this process.
    pub same_user: bool,
}

impl ProcessTarget {
    /// Target for the process holding a port.
    #[must_use]
    pub fn from_entry(entry: &PortEntry) -> Self {
        Self {
            pid: entry.pid,
            name: entry.process_name.clone(),
            exe: entry.exe.clone(),
            started_at: entry.started_at,
            same_user: entry.same_user,
        }
    }

    /// Target for a process from a [`ProcessTable`] scan.
    #[must_use]
    pub fn from_facts(facts: &ProcessFacts, table: &ProcessTable) -> Self {
        Self {
            pid: facts.pid,
            name: facts.name.clone(),
            exe: facts.exe.clone(),
            started_at: facts.started_at,
            same_user: table.is_current_user(facts.user.as_deref()),
        }
    }

    /// Which protected substring, if any, matches this process.
    #[must_use]
    pub fn protected_match(&self, extra: &[String]) -> Option<String> {
        protected_in(&self.name, self.exe.as_deref(), extra)
    }
}

/// Detect a supervisor in the target's ancestry (hint only; nothing is killed upward).
#[must_use]
pub fn supervisor_hint(
    entry: &PortEntry,
    ancestors: &[&crate::process::ProcessFacts],
) -> Option<String> {
    let own = entry.cmdline.join(" ").to_ascii_lowercase();
    let chain = std::iter::once(own).chain(
        ancestors
            .iter()
            .take(4)
            .map(|a| a.cmdline.join(" ").to_ascii_lowercase()),
    );
    for (index, cmd) in chain.enumerate() {
        for (needle, hint) in SUPERVISOR_HINTS {
            if cmd.contains(needle) && (index > 0 || *needle == "--reload" || *needle == "--watch")
            {
                return Some((*hint).to_owned());
            }
        }
    }
    None
}

#[derive(Clone)]
struct Target {
    pid: u32,
    name: String,
    started_at: Option<u64>,
}

/// Full report of a [`stop_process_safely`] call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopReport {
    /// Target PID.
    pub pid: u32,
    /// Target process name.
    pub process_name: String,
    /// Outcome for the main process.
    pub outcome: KillOutcome,
    /// Outcomes for descendants (empty when `kill_tree` is off).
    pub children: Vec<ChildOutcome>,
    /// Wall-clock time spent.
    pub elapsed_ms: u64,
}

impl StopReport {
    /// The target and every descendant are gone (or were never there).
    #[must_use]
    pub fn all_gone(&self) -> bool {
        let gone = |o: &KillOutcome| {
            matches!(
                o,
                KillOutcome::AlreadyGone | KillOutcome::Terminated | KillOutcome::Forced
            )
        };
        gone(&self.outcome) && self.children.iter().all(|c| gone(&c.outcome))
    }
}

/// What the engine did; the public entry points add port or process details.
struct Run {
    outcome: KillOutcome,
    children: Vec<ChildOutcome>,
    /// Every PID that was a target (the main process alone when nothing was signalled).
    pids: Vec<u32>,
}

/// Terminate the process holding `target.port`, safely.
///
/// # Errors
///
/// Returns [`Error::Discovery`] if the socket table cannot be re-read for
/// verification, or [`Error::Kill`] for OS-level failures other than permission
/// problems (those are reported inside the [`KillReport`]).
pub fn kill_safely(target: &PortEntry, options: &KillOptions) -> Result<KillReport> {
    let started = Instant::now();
    let process = ProcessTarget::from_entry(target);
    let hint = if refuse_reason(&process, options).is_none() {
        detect_supervisor_hint(target)
    } else {
        None
    };
    let run = terminate(&process, options, &|pids| {
        port_free(target, pids).map(|free| !free)
    })?;
    let port_free = match run.outcome {
        KillOutcome::Refused { .. } => false,
        _ => port_free(target, &run.pids)?,
    };
    let mut report = KillReport {
        port: target.port,
        protocol: target.protocol,
        pid: target.pid,
        process_name: target.process_name.clone(),
        outcome: run.outcome,
        children: run.children,
        port_free,
        supervisor_hint: hint,
        elapsed_ms: 0,
    };
    report.elapsed_ms = elapsed_ms(started);
    Ok(report)
}

fn detect_supervisor_hint(target: &PortEntry) -> Option<String> {
    if target.pid <= 1 || target.pid == std::process::id() {
        return supervisor_hint(target, &[]);
    }
    let mut system = System::new();
    let mut roots = vec![target.pid];
    if let Some(parent) = target.parent_pid.filter(|p| *p > 1) {
        roots.push(parent);
    }
    let table = ProcessTable::collect(&mut system, &roots);
    let mut ancestors = table.ancestors(target.pid);
    if ancestors.is_empty() {
        if let Some(parent) = target.parent_pid.and_then(|p| table.get(p)) {
            ancestors.push(parent);
            ancestors.extend(table.ancestors(parent.pid));
        }
    }
    supervisor_hint(target, &ancestors)
}

/// Terminate a process that is not addressed by a port (an agent session, a leftover
/// from one), under the same rules as [`kill_safely`]: refusals first, identity
/// re-check, graceful signal to the process and (with `kill_tree`) its descendants,
/// backoff polling, and the forceful signal only when `force_after_grace` is set.
#[must_use]
pub fn stop_process_safely(target: &ProcessTarget, options: &KillOptions) -> StopReport {
    let started = Instant::now();
    // Without a port there is nothing fallible to verify against.
    let run = terminate(target, options, &|_| Ok(false)).unwrap_or_else(|_| Run {
        outcome: KillOutcome::StillRunning,
        children: Vec::new(),
        pids: vec![target.pid],
    });
    StopReport {
        pid: target.pid,
        process_name: target.name.clone(),
        outcome: run.outcome,
        children: run.children,
        elapsed_ms: elapsed_ms(started),
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The one engine behind every termination. `still_held(pids)` reports whether the
/// resource being freed (a port) is still held by any of `pids`.
fn terminate(
    target: &ProcessTarget,
    options: &KillOptions,
    still_held: &dyn Fn(&[u32]) -> Result<bool>,
) -> Result<Run> {
    let single = |outcome| Run {
        outcome,
        children: Vec::new(),
        pids: vec![target.pid],
    };
    if let Some(reason) = refuse_reason(target, options) {
        return Ok(single(KillOutcome::Refused { reason }));
    }

    let mut system = System::new();
    let main = match identify(&mut system, target) {
        Identity::Gone => return Ok(single(KillOutcome::AlreadyGone)),
        Identity::Mismatch(actual) => {
            return Ok(single(KillOutcome::Refused {
                reason: RefuseReason::IdentityMismatch {
                    expected: target.name.clone(),
                    actual,
                },
            }));
        }
        Identity::Same(t) => t,
    };

    // Each descendant passes the same refusals as the target (other user, protected
    // list); a refused one is left running and its own subtree is not entered.
    let (children, refused) = if options.kill_tree {
        let snapshot = tree_snapshot(&mut system);
        walk_tree(target.pid, &snapshot, std::process::id(), options)
    } else {
        (Vec::new(), Vec::new())
    };
    let mut all: Vec<Target> = Vec::with_capacity(children.len() + 1);
    all.push(main);
    all.extend(children);
    let pids: Vec<u32> = all.iter().map(|t| t.pid).collect();

    let graceful = signal_all(&mut system, &all, false);
    let mut survivors = wait_until_gone(&mut system, &all, still_held, options.grace)?;

    let mut forced_pids: BTreeSet<u32> = BTreeSet::new();
    let mut forced_sig: BTreeMap<u32, bool> = BTreeMap::new();
    if !survivors.is_empty() && options.force_after_grace {
        // Only processes still alive with their recorded start time: a pid that
        // exited during the grace period may already belong to someone else.
        let remaining: Vec<Target> = all
            .iter()
            .filter(|t| survivors.contains(&t.pid))
            .cloned()
            .collect();
        forced_pids = remaining.iter().map(|t| t.pid).collect();
        forced_sig = signal_all(&mut system, &remaining, true);
        survivors = wait_until_gone(&mut system, &remaining, still_held, Duration::from_secs(1))?;
    }

    Ok(Run {
        outcome: outcome_for(target.pid, &survivors, &graceful, &forced_pids, &forced_sig),
        children: all
            .iter()
            .skip(1)
            .map(|t| ChildOutcome {
                pid: t.pid,
                name: t.name.clone(),
                outcome: outcome_for(t.pid, &survivors, &graceful, &forced_pids, &forced_sig),
            })
            .chain(refused)
            .collect(),
        pids,
    })
}

fn outcome_for(
    pid: u32,
    survivors: &BTreeSet<u32>,
    graceful: &BTreeMap<u32, bool>,
    forced_pids: &BTreeSet<u32>,
    forced_sig: &BTreeMap<u32, bool>,
) -> KillOutcome {
    if survivors.contains(&pid) {
        if graceful.get(&pid) == Some(&false)
            && (!forced_pids.contains(&pid) || forced_sig.get(&pid) == Some(&false))
        {
            KillOutcome::PermissionDenied
        } else {
            KillOutcome::StillRunning
        }
    } else if forced_pids.contains(&pid) && forced_sig.get(&pid) == Some(&true) {
        // Only a SIGKILL that was actually delivered: a process that exits during the
        // grace period is `Terminated`, and one the signal never reached is not `Forced`.
        KillOutcome::Forced
    } else {
        KillOutcome::Terminated
    }
}

fn refuse_reason(target: &ProcessTarget, options: &KillOptions) -> Option<RefuseReason> {
    if target.pid <= 1 {
        return Some(RefuseReason::SystemPid);
    }
    if target.pid == std::process::id() {
        return Some(RefuseReason::OwnProcess);
    }
    if !target.same_user {
        return Some(RefuseReason::OtherUser);
    }
    if !options.allow_protected {
        if let Some(matched) = target.protected_match(&options.protected) {
            return Some(RefuseReason::Protected { matched });
        }
    }
    None
}

enum Identity {
    Gone,
    Mismatch(String),
    Same(Target),
}

fn refresh(system: &mut System, pids: &[u32]) {
    let pids: Vec<Pid> = pids.iter().map(|p| Pid::from_u32(*p)).collect();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        true,
        ProcessRefreshKind::nothing(),
    );
}

fn identify(system: &mut System, target: &ProcessTarget) -> Identity {
    refresh(system, &[target.pid]);
    let Some(process) = system.process(Pid::from_u32(target.pid)) else {
        return Identity::Gone;
    };
    let name = process.name().to_string_lossy().into_owned();
    let started_at = Some(process.start_time()).filter(|t| *t > 0);
    let same_start = match (target.started_at, started_at) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    };
    if !same_start || (!name.is_empty() && !target.name.is_empty() && name != target.name) {
        return Identity::Mismatch(name);
    }
    Identity::Same(Target {
        pid: target.pid,
        name,
        started_at,
    })
}

/// One process in a [`tree_snapshot`].
struct Node {
    pid: u32,
    parent: Option<u32>,
    name: String,
    exe: Option<PathBuf>,
    started_at: Option<u64>,
    /// Owner, as an opaque comparable string (`None` when the OS did not say).
    user: Option<String>,
}

/// The process table in one pass, plus the user running this code.
struct Snapshot {
    nodes: Vec<Node>,
    me_user: Option<String>,
}

fn tree_snapshot(system: &mut System) -> Snapshot {
    let kind = ProcessRefreshKind::nothing()
        .with_user(UpdateKind::OnlyIfNotSet)
        .with_exe(UpdateKind::OnlyIfNotSet);
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    let user_of = |p: &sysinfo::Process| p.user_id().map(|u| format!("{u:?}"));
    let me_user = system
        .process(Pid::from_u32(std::process::id()))
        .and_then(user_of);
    let nodes = system
        .processes()
        .iter()
        .map(|(pid, p)| Node {
            pid: pid.as_u32(),
            parent: p.parent().map(Pid::as_u32),
            name: p.name().to_string_lossy().into_owned(),
            exe: p.exe().map(Path::to_path_buf),
            started_at: Some(p.start_time()).filter(|t| *t > 0),
            user: user_of(p),
        })
        .collect();
    Snapshot { nodes, me_user }
}

/// BFS from `root` over `snapshot`, excluding `me`, PIDs <= 1, and children whose
/// start time precedes their parent (recycled PID). Bounded by
/// [`crate::process::MAX_DESCENDANTS`]. Returns the descendants to signal and the ones
/// refused (other user, protected list), which are reported and never expanded: a
/// refused process keeps its own children.
fn walk_tree(
    root: u32,
    snapshot: &Snapshot,
    me: u32,
    options: &KillOptions,
) -> (Vec<Target>, Vec<ChildOutcome>) {
    let mut children: BTreeMap<u32, Vec<&Node>> = BTreeMap::new();
    let mut started: BTreeMap<u32, u64> = BTreeMap::new();
    for node in &snapshot.nodes {
        if let Some(t) = node.started_at {
            started.insert(node.pid, t);
        }
        if let Some(parent) = node.parent {
            children.entry(parent).or_default().push(node);
        }
    }
    let mut out = Vec::new();
    let mut refused = Vec::new();
    let mut seen = BTreeSet::from([root]);
    let mut queue = VecDeque::from([root]);
    while let Some(current) = queue.pop_front() {
        let parent_start = started.get(&current).copied();
        for node in children.get(&current).into_iter().flatten() {
            if node.pid <= 1 || node.pid == me {
                continue;
            }
            let plausible = match (parent_start, node.started_at) {
                (Some(p), Some(c)) => c >= p,
                _ => true,
            };
            if !plausible || !seen.insert(node.pid) {
                continue;
            }
            if out.len() + refused.len() >= crate::process::MAX_DESCENDANTS {
                return (out, refused);
            }
            // Unknown owners count as different when ours is known (safe side); when
            // ours is unknown the OS still refuses signals to other users.
            let other_user = snapshot
                .me_user
                .as_ref()
                .is_some_and(|mine| node.user.as_ref() != Some(mine));
            let reason = if other_user {
                Some(RefuseReason::OtherUser)
            } else if options.allow_protected {
                None
            } else {
                protected_in(&node.name, node.exe.as_deref(), &options.protected)
                    .map(|matched| RefuseReason::Protected { matched })
            };
            if let Some(reason) = reason {
                refused.push(ChildOutcome {
                    pid: node.pid,
                    name: node.name.clone(),
                    outcome: KillOutcome::Refused { reason },
                });
                continue;
            }
            out.push(Target {
                pid: node.pid,
                name: node.name.clone(),
                started_at: node.started_at,
            });
            queue.push_back(node.pid);
        }
    }
    (out, refused)
}

/// Send the graceful or forceful signal to every target, parent first, skipping any
/// pid whose start time no longer matches (recycled). Returns pid → "signal delivered".
#[cfg(unix)]
fn signal_all(system: &mut System, targets: &[Target], force: bool) -> BTreeMap<u32, bool> {
    use sysinfo::Signal;
    let pids: Vec<u32> = targets.iter().map(|t| t.pid).collect();
    refresh(system, &pids);
    let signal = if force { Signal::Kill } else { Signal::Term };
    targets
        .iter()
        .map(|t| {
            let delivered = system
                .process(Pid::from_u32(t.pid))
                .filter(|p| same_start(t, p))
                .and_then(|p| p.kill_with(signal))
                .unwrap_or(false);
            (t.pid, delivered)
        })
        .collect()
}

/// Windows has no SIGTERM: `taskkill` asks politely, `/F` terminates. Each target is
/// signalled on its own, never with `/T`, so a descendant the engine refused (another
/// user, the protected list) is not reached through its parent's tree.
#[cfg(windows)]
fn signal_all(system: &mut System, targets: &[Target], force: bool) -> BTreeMap<u32, bool> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let pids: Vec<u32> = targets.iter().map(|t| t.pid).collect();
    refresh(system, &pids);
    let mut out = BTreeMap::new();
    for t in targets {
        let current = system
            .process(Pid::from_u32(t.pid))
            .is_some_and(|p| same_start(t, p));
        if !current {
            out.insert(t.pid, false);
            continue;
        }
        let mut cmd = std::process::Command::new("taskkill");
        cmd.arg("/PID").arg(t.pid.to_string());
        if force {
            cmd.arg("/F");
        }
        cmd.creation_flags(CREATE_NO_WINDOW);
        let delivered = match cmd.output() {
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
                output.status.success() || !stderr.contains("access is denied")
            }
            Err(_) => false,
        };
        out.insert(t.pid, delivered);
    }
    out
}

/// The live process at `t.pid` is the one recorded (start times agree, or one is unknown).
fn same_start(t: &Target, p: &sysinfo::Process) -> bool {
    let start = Some(p.start_time()).filter(|s| *s > 0);
    match (t.started_at, start) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

fn alive(system: &mut System, targets: &[Target]) -> BTreeSet<u32> {
    let pids: Vec<u32> = targets.iter().map(|t| t.pid).collect();
    refresh(system, &pids);
    targets
        .iter()
        .filter(|t| {
            system.process(Pid::from_u32(t.pid)).is_some_and(|p| {
                // A zombie has exited and holds nothing (no sockets, no memory); only
                // its parent can reap it, and that parent is not ours to wait on.
                if p.status() == ProcessStatus::Zombie {
                    return false;
                }
                let start = Some(p.start_time()).filter(|s| *s > 0);
                match (t.started_at, start) {
                    (Some(a), Some(b)) => a == b,
                    _ => true,
                }
            })
        })
        .map(|t| t.pid)
        .collect()
}

fn port_free(target: &PortEntry, pids: &[u32]) -> Result<bool> {
    let listeners = listeners::get_all().map_err(|e| Error::Discovery(e.to_string()))?;
    let wanted = match target.protocol {
        Protocol::Tcp => listeners::Protocol::TCP,
        Protocol::Udp => listeners::Protocol::UDP,
    };
    Ok(!listeners.iter().any(|l| {
        l.socket.port() == target.port && l.protocol == wanted && pids.contains(&l.process.pid)
    }))
}

/// Poll with exponential backoff (10 ms → 250 ms) until every target is gone and
/// `still_held` says the resource is free, or `timeout` elapses. Returns surviving PIDs.
fn wait_until_gone(
    system: &mut System,
    targets: &[Target],
    still_held: &dyn Fn(&[u32]) -> Result<bool>,
    timeout: Duration,
) -> Result<BTreeSet<u32>> {
    let deadline = Instant::now() + timeout;
    let mut delay = Duration::from_millis(10);
    let pids: Vec<u32> = targets.iter().map(|t| t.pid).collect();
    loop {
        let survivors = alive(system, targets);
        if survivors.is_empty() && !still_held(&pids)? {
            return Ok(survivors);
        }
        if Instant::now() >= deadline {
            return Ok(survivors);
        }
        std::thread::sleep(delay.min(deadline.saturating_duration_since(Instant::now())));
        delay = (delay * 2).min(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::{Category, Classification};
    use crate::model::BindScope;
    use std::net::TcpListener;

    fn entry(pid: u32, name: &str, port: u16) -> PortEntry {
        PortEntry {
            port,
            protocol: Protocol::Tcp,
            bind_addrs: vec![std::net::Ipv4Addr::LOCALHOST.into()],
            scope: BindScope::Loopback,
            pid,
            parent_pid: None,
            process_name: name.to_owned(),
            exe: None,
            cmdline: vec![name.to_owned()],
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

    #[test]
    fn refuses_protected_system_and_self() {
        let opts = KillOptions::default();
        let postgres = kill_safely(&entry(4242, "postgres", 5432), &opts).expect("report");
        assert!(matches!(
            postgres.outcome,
            KillOutcome::Refused {
                reason: RefuseReason::Protected { .. }
            }
        ));
        let init = kill_safely(&entry(1, "launchd", 1), &opts).expect("report");
        assert_eq!(
            init.outcome,
            KillOutcome::Refused {
                reason: RefuseReason::SystemPid
            }
        );
        let me = kill_safely(&entry(std::process::id(), "test", 1), &opts).expect("report");
        assert_eq!(
            me.outcome,
            KillOutcome::Refused {
                reason: RefuseReason::OwnProcess
            }
        );
        let mut other = entry(4242, "node", 3000);
        other.same_user = false;
        let r = kill_safely(&other, &opts).expect("report");
        assert_eq!(
            r.outcome,
            KillOutcome::Refused {
                reason: RefuseReason::OtherUser
            }
        );
    }

    #[test]
    fn missing_pid_is_already_gone() {
        let r = kill_safely(
            &entry(u32::MAX - 7, "ghost", 65000),
            &KillOptions::default(),
        )
        .expect("report");
        assert_eq!(r.outcome, KillOutcome::AlreadyGone);
        assert!(r.port_free);
    }

    #[test]
    fn terminates_a_child_process_and_frees_its_port() {
        let probe = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = probe.local_addr().expect("addr").port();
        drop(probe);

        // A child that listens on the port and sleeps; python3 is available on CI images.
        let script = format!(
            "import socket,time\ns=socket.socket()\ns.bind(('127.0.0.1',{port}))\ns.listen()\ntime.sleep(60)"
        );
        let Ok(mut child) = std::process::Command::new("python3")
            .arg("-c")
            .arg(&script)
            .spawn()
        else {
            eprintln!("python3 unavailable; skipping");
            return;
        };
        let pid = child.id();
        // Give it a moment to bind.
        let mut bound = false;
        for _ in 0..50 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                bound = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(bound, "child never bound the port");

        let mut target = entry(pid, "python3", port);
        target.process_name = String::new(); // name differs per platform; skip the name check
        let report = kill_safely(&target, &KillOptions::default()).expect("report");
        let _ = child.wait();
        assert!(
            matches!(
                report.outcome,
                KillOutcome::Terminated | KillOutcome::Forced
            ),
            "{report:?}"
        );
        assert!(report.port_free, "{report:?}");
    }

    fn target_for(child: &std::process::Child) -> ProcessTarget {
        ProcessTarget {
            pid: child.id(),
            name: String::new(),
            exe: None,
            started_at: None,
            same_user: true,
        }
    }

    #[test]
    fn stop_process_terminates_a_tree_without_a_port() {
        // `sh` forks a `sleep` child, so the tree has two levels.
        let Ok(mut child) = std::process::Command::new("sh")
            .arg("-c")
            .arg("sleep 60 & wait")
            .spawn()
        else {
            eprintln!("sh unavailable; skipping");
            return;
        };
        std::thread::sleep(Duration::from_millis(200));
        let report = stop_process_safely(&target_for(&child), &KillOptions::default());
        let _ = child.wait();
        assert!(
            matches!(
                report.outcome,
                KillOutcome::Terminated | KillOutcome::Forced
            ),
            "{report:?}"
        );
        assert!(report.all_gone(), "{report:?}");
    }

    // Zombies are a Unix state; Windows has none (and its `sh` is Git Bash, slow to start).
    #[cfg(unix)]
    #[test]
    fn an_exited_unreaped_child_is_not_alive() {
        // Exits at once; until `wait` it stays a zombie, which must count as gone, or
        // stopping a process whose parent never reaps it would always time out.
        let Ok(mut child) = std::process::Command::new("sh")
            .arg("-c")
            .arg("exit 0")
            .spawn()
        else {
            eprintln!("sh unavailable; skipping");
            return;
        };
        std::thread::sleep(Duration::from_millis(300));
        let mut system = System::new();
        let target = Target {
            pid: child.id(),
            name: String::new(),
            started_at: None,
        };
        let survivors = alive(&mut system, &[target]);
        let _ = child.wait();
        assert!(survivors.is_empty(), "{survivors:?}");
    }

    #[test]
    fn stop_process_refuses_protected_recycled_and_self() {
        let opts = KillOptions::default();
        let postgres = ProcessTarget {
            pid: 4242,
            name: "postgres".into(),
            same_user: true,
            ..ProcessTarget::default()
        };
        assert!(matches!(
            stop_process_safely(&postgres, &opts).outcome,
            KillOutcome::Refused {
                reason: RefuseReason::Protected { .. }
            }
        ));
        let me = ProcessTarget {
            pid: std::process::id(),
            same_user: true,
            ..ProcessTarget::default()
        };
        assert_eq!(
            stop_process_safely(&me, &opts).outcome,
            KillOutcome::Refused {
                reason: RefuseReason::OwnProcess
            }
        );

        let Ok(mut child) = std::process::Command::new("sleep").arg("60").spawn() else {
            eprintln!("sleep unavailable; skipping");
            return;
        };
        // Recorded with a start time the live process cannot have: a recycled PID.
        let stale = ProcessTarget {
            started_at: Some(1),
            ..target_for(&child)
        };
        let report = stop_process_safely(&stale, &opts);
        assert!(
            matches!(
                report.outcome,
                KillOutcome::Refused {
                    reason: RefuseReason::IdentityMismatch { .. }
                }
            ),
            "{report:?}"
        );
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn missing_process_is_already_gone() {
        let ghost = ProcessTarget {
            pid: u32::MAX - 7,
            name: "ghost".into(),
            same_user: true,
            ..ProcessTarget::default()
        };
        let report = stop_process_safely(&ghost, &KillOptions::default());
        assert_eq!(report.outcome, KillOutcome::AlreadyGone);
        assert!(report.all_gone());
    }

    fn node(pid: u32, parent: u32, name: &str, user: &str) -> Node {
        Node {
            pid,
            parent: Some(parent),
            name: name.into(),
            exe: None,
            started_at: Some(100),
            user: Some(user.into()),
        }
    }

    #[test]
    fn tree_walk_refuses_protected_and_foreign_children_and_keeps_their_subtrees() {
        // 10 (agent shell) -> 11 node -> 12 esbuild
        //                  -> 20 postgres -> 21 postgres worker
        //                  -> 30 other user's helper -> 31 its child
        let snapshot = Snapshot {
            nodes: vec![
                node(11, 10, "node", "me"),
                node(12, 11, "esbuild", "me"),
                node(20, 10, "postgres", "me"),
                node(21, 20, "worker", "me"),
                node(30, 10, "helper", "root"),
                node(31, 30, "child", "me"),
            ],
            me_user: Some("me".into()),
        };
        let (signal, refused) = walk_tree(10, &snapshot, 999, &KillOptions::default());
        let mut pids: Vec<u32> = signal.iter().map(|t| t.pid).collect();
        pids.sort_unstable();
        assert_eq!(pids, vec![11, 12]);
        let reasons: BTreeMap<u32, KillOutcome> =
            refused.into_iter().map(|c| (c.pid, c.outcome)).collect();
        assert_eq!(reasons.len(), 2, "{reasons:?}");
        assert!(matches!(
            reasons[&20],
            KillOutcome::Refused {
                reason: RefuseReason::Protected { .. }
            }
        ));
        assert_eq!(
            reasons[&30],
            KillOutcome::Refused {
                reason: RefuseReason::OtherUser
            }
        );

        // The protected override reaches children too; other users never.
        let allow = KillOptions {
            allow_protected: true,
            ..KillOptions::default()
        };
        let (signal, refused) = walk_tree(10, &snapshot, 999, &allow);
        let mut pids: Vec<u32> = signal.iter().map(|t| t.pid).collect();
        pids.sort_unstable();
        assert_eq!(pids, vec![11, 12, 20, 21]);
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].pid, 30);

        // An unknown owner counts as another user when ours is known.
        let unknown = Snapshot {
            nodes: vec![Node {
                user: None,
                ..node(11, 10, "node", "me")
            }],
            me_user: Some("me".into()),
        };
        let (signal, refused) = walk_tree(10, &unknown, 999, &KillOptions::default());
        assert!(signal.is_empty(), "{} targets", signal.len());
        assert_eq!(refused.len(), 1);
    }

    #[test]
    fn supervisor_hint_from_parent_cmdline() {
        let e = entry(5, "node", 3000);
        let parent = crate::process::ProcessFacts {
            pid: 4,
            parent_pid: Some(1),
            name: "node".into(),
            exe: None,
            cmdline: vec!["node".into(), "/x/nodemon/bin/nodemon.js".into()],
            cwd: None,
            started_at: None,
            user: None,
            cpu_percent: 0.0,
            memory_bytes: 0,
            markers: BTreeMap::new(),
        };
        assert!(supervisor_hint(&e, &[&parent])
            .expect("hint")
            .contains("nodemon"));
        assert!(supervisor_hint(&e, &[]).is_none());
    }

    #[test]
    fn empty_protected_entries_do_not_match_everything() {
        let extra = vec![String::new(), "   ".into(), "\t".into()];
        assert_eq!(protected_in("node", None, &extra), None);
        assert_eq!(
            protected_in("my-custom-app", None, &[String::new(), "custom".into()]),
            Some("custom".into())
        );
    }

    #[test]
    fn outcome_for_tracks_per_pid_forced_and_permission_denied() {
        // PID 10 needed SIGKILL and exited; PID 11 exited during grace; PID 12 got EPERM on both.
        let survivors = BTreeSet::from([12]);
        let graceful = BTreeMap::from([(10, true), (11, true), (12, false)]);
        let forced_pids = BTreeSet::from([10, 12]);
        let forced_sig = BTreeMap::from([(10, true), (12, false)]);
        assert_eq!(
            outcome_for(10, &survivors, &graceful, &forced_pids, &forced_sig),
            KillOutcome::Forced
        );
        assert_eq!(
            outcome_for(11, &survivors, &graceful, &forced_pids, &forced_sig),
            KillOutcome::Terminated
        );
        assert_eq!(
            outcome_for(12, &survivors, &graceful, &forced_pids, &forced_sig),
            KillOutcome::PermissionDenied
        );
        // A process recorded for escalation whose SIGKILL was never delivered (it exited
        // on its own between the two waits) is `Terminated`, not `Forced`.
        let exited = BTreeSet::new();
        let g3 = BTreeMap::from([(14, true)]);
        let fp3 = BTreeSet::from([14]);
        let fs3 = BTreeMap::from([(14, false)]);
        assert_eq!(
            outcome_for(14, &exited, &g3, &fp3, &fs3),
            KillOutcome::Terminated
        );
        // Surviving PID whose SIGTERM succeeded (or SIGKILL succeeded) is StillRunning.
        let still = BTreeSet::from([13]);
        let g2 = BTreeMap::from([(13, true)]);
        let fp2 = BTreeSet::from([13]);
        let fs2 = BTreeMap::from([(13, true)]);
        assert_eq!(
            outcome_for(13, &still, &g2, &fp2, &fs2),
            KillOutcome::StillRunning
        );
        // EPERM without force escalation is also PermissionDenied.
        let g3 = BTreeMap::from([(14, false)]);
        assert_eq!(
            outcome_for(
                14,
                &BTreeSet::from([14]),
                &g3,
                &BTreeSet::new(),
                &BTreeMap::new()
            ),
            KillOutcome::PermissionDenied
        );
    }

    #[test]
    fn walk_tree_skips_recycled_pids_older_than_parent_and_uses_bfs() {
        let snapshot = Snapshot {
            nodes: vec![
                Node {
                    started_at: Some(200),
                    ..node(10, 1, "root", "me")
                },
                Node {
                    started_at: Some(210),
                    ..node(11, 10, "child-a", "me")
                },
                Node {
                    started_at: Some(220),
                    ..node(12, 10, "child-b", "me")
                },
                Node {
                    started_at: Some(230),
                    ..node(13, 11, "grandchild", "me")
                },
                // Started before parent 10: recycled PID, must be skipped.
                Node {
                    started_at: Some(50),
                    ..node(14, 10, "recycled", "me")
                },
            ],
            me_user: Some("me".into()),
        };
        let (signal, refused) = walk_tree(10, &snapshot, 999, &KillOptions::default());
        assert!(refused.is_empty(), "{refused:?}");
        let pids: Vec<u32> = signal.iter().map(|t| t.pid).collect();
        // True BFS visits both depth-1 children (11, 12) before depth-2 grandchild (13).
        assert_eq!(pids, vec![11, 12, 13]);
    }
}
