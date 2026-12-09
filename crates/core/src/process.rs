//! Per-poll table of process facts for listener processes and their ancestors.
//!
//! Attribution needs to look *up* the process tree (who launched this server?), so the
//! table is built by refreshing the listener PIDs, then their parents, and so on, up
//! to a bounded depth. Only allowlisted environment variables are ever copied out of
//! a process environment; the raw environment never leaves this module.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::PathBuf;

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// Keep a child process from opening a console window.
///
/// The release app is a Windows GUI-subsystem program, so every console child (`git`,
/// `curl`, `powershell`, a `.cmd` shim) would flash a window. On Windows this sets
/// `CREATE_NO_WINDOW`; elsewhere it does nothing. Piped stdio works without a console.
pub fn no_console_window(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000)
    }
    #[cfg(not(windows))]
    {
        cmd
    }
}

/// Maximum number of parent hops followed when building the table.
pub const MAX_ANCESTOR_DEPTH: usize = 24;

/// Most descendants [`ProcessTable::descendants`] returns; a fork bomb should not
/// turn one footprint into an unbounded walk.
pub const MAX_DESCENDANTS: usize = 4096;

/// Environment variables that may be read from other processes. Everything else is
/// ignored, because environments hold secrets (`CLAUDE_CODE_MESSAGING_TOKEN`,
/// `AIDER_API_KEY`, database URLs). Keep this list short and reviewable.
pub const MARKER_KEYS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_PID",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_ENTRYPOINT",
    "CODEX_THREAD_ID",
    "CODEX_SESSION_ID",
    "CODEX_SANDBOX",
    "CURSOR_AGENT",
    "CURSOR_TRACE_ID",
    "GEMINI_CLI",
    "TERM_PROGRAM",
    "TERM_SESSION_ID",
    "ITERM_SESSION_ID",
    "WT_SESSION",
    "KITTY_WINDOW_ID",
    "WEZTERM_PANE",
    "TMUX_PANE",
    "VSCODE_GIT_ASKPASS_MAIN",
    "VSCODE_GIT_ASKPASS_NODE",
    "CODEIUM_EDITOR_APP_ROOT",
    "OPENCODE",
    "OPENCODE_BIN_PATH",
    "OPENCODE_SERVER",
    "AMP_CURRENT_THREAD_ID",
    "AGENT",
    "AI_AGENT",
    "CRUSH",
    "OZ_RUN_ID",
    "AUGMENT_AGENT",
    "QWEN_CODE",
    "PI_CODING_AGENT",
    "CONDUCTOR_WORKSPACE_NAME",
    "YARDMASTER_OWNER",
    "YARDMASTER_SESSION",
    "PORTNANNY_OWNER",
    "PORTNANNY_SESSION",
];

/// Longest marker value kept; longer values are truncated.
const MAX_MARKER_LEN: usize = 256;

/// Facts about one process, captured at one poll.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessFacts {
    /// Process ID.
    pub pid: u32,
    /// Parent process ID, when known.
    pub parent_pid: Option<u32>,
    /// Short process name from the kernel.
    pub name: String,
    /// Executable path, when readable.
    pub exe: Option<PathBuf>,
    /// Command line, sanitised against the macOS argv/env overrun (see
    /// [`sanitize_cmdline`]) but **not** redacted.
    pub cmdline: Vec<String>,
    /// Working directory, when readable.
    pub cwd: Option<PathBuf>,
    /// Unix start time in seconds; `None` when the OS reports 0.
    pub started_at: Option<u64>,
    /// Owning user identifier as an opaque string.
    pub user: Option<String>,
    /// CPU percent since the previous refresh of the same `System`.
    pub cpu_percent: f32,
    /// Resident memory in bytes.
    pub memory_bytes: u64,
    /// Allowlisted environment markers present on this process.
    pub markers: BTreeMap<&'static str, String>,
}

impl ProcessFacts {
    /// Lower-cased executable basename, falling back to the kernel name.
    #[must_use]
    pub fn exe_basename(&self) -> String {
        self.exe
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or_else(|| self.name.clone(), |n| n.to_string_lossy().into_owned())
            .to_ascii_lowercase()
    }
}

/// Owns the `sysinfo` state for repeated whole-machine process scans, so crates outside
/// the core never depend on `sysinfo` directly. Keep one alive between scans: CPU
/// percentages are deltas between two refreshes.
pub struct ProcessScanner {
    system: System,
}

impl Default for ProcessScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for ProcessScanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessScanner").finish_non_exhaustive()
    }
}

impl ProcessScanner {
    /// Scanner with an empty process cache.
    #[must_use]
    pub fn new() -> Self {
        Self {
            system: System::new(),
        }
    }

    /// Every visible process, without environment markers ([`ProcessTable::collect_all`]).
    pub fn all(&mut self) -> ProcessTable {
        ProcessTable::collect_all(&mut self.system)
    }

    /// Read allowlisted markers for `pids` into `table` ([`ProcessTable::load_markers`]).
    pub fn load_markers(&mut self, table: &mut ProcessTable, pids: &[u32]) {
        table.load_markers(&mut self.system, pids);
    }
}

/// Process facts keyed by PID, plus the identity of the current process.
#[derive(Debug, Default)]
pub struct ProcessTable {
    facts: BTreeMap<u32, ProcessFacts>,
    current_pid: u32,
    current_user: Option<String>,
}

impl ProcessTable {
    /// Build a table containing `roots`, all their ancestors (bounded), and the current
    /// process. `system` is reused between polls so CPU percentages are meaningful.
    pub fn collect(system: &mut System, roots: &[u32]) -> Self {
        let current_pid = sysinfo::get_current_pid().map_or(0, Pid::as_u32);
        let mut table = Self {
            facts: BTreeMap::new(),
            current_pid,
            current_user: None,
        };

        let mut frontier: BTreeSet<u32> = roots.iter().copied().collect();
        frontier.insert(current_pid);
        for _ in 0..=MAX_ANCESTOR_DEPTH {
            if frontier.is_empty() {
                break;
            }
            let pids: Vec<Pid> = frontier.iter().map(|p| Pid::from_u32(*p)).collect();
            table.refresh(system, &pids);
            let mut next = BTreeSet::new();
            for pid in &frontier {
                if let Some(parent) = table.facts.get(pid).and_then(|f| f.parent_pid) {
                    if parent > 1 && !table.facts.contains_key(&parent) {
                        next.insert(parent);
                    }
                }
            }
            frontier = next;
        }

        table.current_user = table.facts.get(&current_pid).and_then(|f| f.user.clone());
        table
    }

    /// Build a table of **every** process the OS lets this user see, without
    /// environment markers (reading hundreds of environments is slow and needless).
    /// Use [`ProcessTable::load_markers`] for the few PIDs whose markers matter.
    /// `system` is reused between calls so CPU percentages are meaningful.
    pub fn collect_all(system: &mut System) -> Self {
        let current_pid = sysinfo::get_current_pid().map_or(0, Pid::as_u32);
        let kind = ProcessRefreshKind::nothing()
            .with_cpu()
            .with_memory()
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .with_cwd(UpdateKind::OnlyIfNotSet)
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_user(UpdateKind::OnlyIfNotSet);
        system.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        let facts: BTreeMap<u32, ProcessFacts> = system
            .processes()
            .values()
            .map(|p| {
                let mut f = facts_from(p);
                // A process refreshed earlier with its environment keeps it in
                // `system`; only `load_markers` decides whose markers are exposed.
                f.markers.clear();
                (f.pid, f)
            })
            .collect();
        let current_user = facts.get(&current_pid).and_then(|f| f.user.clone());
        Self {
            facts,
            current_pid,
            current_user,
        }
    }

    /// Read the allowlisted environment markers of `pids` (already in the table).
    pub fn load_markers(&mut self, system: &mut System, pids: &[u32]) {
        let wanted: Vec<Pid> = pids
            .iter()
            .filter(|p| self.facts.contains_key(p))
            .map(|p| Pid::from_u32(*p))
            .collect();
        if wanted.is_empty() {
            return;
        }
        let kind = ProcessRefreshKind::nothing().with_environ(UpdateKind::OnlyIfNotSet);
        system.refresh_processes_specifics(ProcessesToUpdate::Some(&wanted), false, kind);
        for pid in wanted {
            if let (Some(process), Some(facts)) =
                (system.process(pid), self.facts.get_mut(&pid.as_u32()))
            {
                facts.markers = extract_markers(process.environ());
            }
        }
    }

    /// Make sure `pids` are present (used for session PIDs learned from markers).
    pub fn ensure(&mut self, system: &mut System, pids: &[u32]) {
        let missing: Vec<Pid> = pids
            .iter()
            .filter(|p| !self.facts.contains_key(p))
            .map(|p| Pid::from_u32(*p))
            .collect();
        if !missing.is_empty() {
            self.refresh(system, &missing);
        }
    }

    fn refresh(&mut self, system: &mut System, pids: &[Pid]) {
        let kind = ProcessRefreshKind::nothing()
            .with_cpu()
            .with_memory()
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .with_cwd(UpdateKind::OnlyIfNotSet)
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_user(UpdateKind::OnlyIfNotSet)
            .with_environ(UpdateKind::OnlyIfNotSet);
        system.refresh_processes_specifics(ProcessesToUpdate::Some(pids), true, kind);
        for pid in pids {
            if let Some(process) = system.process(*pid) {
                self.facts.insert(pid.as_u32(), facts_from(process));
            }
        }
    }

    /// Facts for `pid`, if it was collected.
    #[must_use]
    pub fn get(&self, pid: u32) -> Option<&ProcessFacts> {
        self.facts.get(&pid)
    }

    /// PID of the process running this code.
    #[must_use]
    pub fn current_pid(&self) -> u32 {
        self.current_pid
    }

    /// `true` when `user` is the user running this code (unknown users count as
    /// different, which errs on the safe side for kills).
    #[must_use]
    pub fn is_current_user(&self, user: Option<&str>) -> bool {
        match (user, self.current_user.as_deref()) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }

    /// Ancestors of `pid`, nearest first, cycle-guarded, excluding `pid` itself.
    #[must_use]
    pub fn ancestors(&self, pid: u32) -> Vec<&ProcessFacts> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::from([pid]);
        let mut current = self.facts.get(&pid).and_then(|f| f.parent_pid);
        while let Some(p) = current {
            if !seen.insert(p) || out.len() >= MAX_ANCESTOR_DEPTH {
                break;
            }
            let Some(facts) = self.facts.get(&p) else {
                break;
            };
            out.push(facts);
            current = facts.parent_pid;
        }
        out
    }

    /// Every process below `pid`, breadth first, excluding `pid` itself. A child must
    /// not have started before its parent, so a recycled PID that happens to name the
    /// old parent is not adopted. Bounded by [`MAX_DESCENDANTS`].
    #[must_use]
    pub fn descendants(&self, pid: u32) -> Vec<&ProcessFacts> {
        let mut children: BTreeMap<u32, Vec<&ProcessFacts>> = BTreeMap::new();
        for facts in self.facts.values() {
            if let Some(parent) = facts.parent_pid.filter(|p| *p != facts.pid) {
                children.entry(parent).or_default().push(facts);
            }
        }
        let mut out = Vec::new();
        let mut seen = BTreeSet::from([pid]);
        let mut queue = std::collections::VecDeque::from([pid]);
        while let Some(parent) = queue.pop_front() {
            let parent_start = self.facts.get(&parent).and_then(|f| f.started_at);
            for child in children.get(&parent).map(Vec::as_slice).unwrap_or_default() {
                let plausible = match (parent_start, child.started_at) {
                    (Some(p), Some(c)) => c >= p,
                    _ => true,
                };
                if !plausible || !seen.insert(child.pid) {
                    continue;
                }
                if out.len() >= MAX_DESCENDANTS {
                    return out;
                }
                out.push(*child);
                queue.push_back(child.pid);
            }
        }
        out
    }

    /// Iterate over every collected process.
    pub fn iter(&self) -> impl Iterator<Item = &ProcessFacts> {
        self.facts.values()
    }

    /// Build a table from pre-computed facts (tests and fakes).
    #[doc(hidden)]
    #[must_use]
    pub fn from_facts(all: Vec<ProcessFacts>, current_pid: u32) -> Self {
        let current_user = all
            .iter()
            .find(|f| f.pid == current_pid)
            .and_then(|f| f.user.clone());
        Self {
            facts: all.into_iter().map(|f| (f.pid, f)).collect(),
            current_pid,
            current_user,
        }
    }
}

fn facts_from(process: &sysinfo::Process) -> ProcessFacts {
    ProcessFacts {
        pid: process.pid().as_u32(),
        parent_pid: process.parent().map(Pid::as_u32),
        name: crate::redact::strip_control(&process.name().to_string_lossy()),
        exe: process.exe().map(std::path::Path::to_path_buf),
        cmdline: sanitize_cmdline(process.cmd()),
        cwd: process.cwd().map(std::path::Path::to_path_buf),
        started_at: Some(process.start_time()).filter(|t| *t > 0),
        user: process.user_id().map(user_string),
        cpu_percent: process.cpu_usage(),
        memory_bytes: process.memory(),
        markers: extract_markers(process.environ()),
    }
}

#[cfg(unix)]
fn user_string(uid: &sysinfo::Uid) -> String {
    (**uid).to_string()
}

#[cfg(not(unix))]
fn user_string(uid: &sysinfo::Uid) -> String {
    format!("{uid:?}")
}

/// Copy allowlisted `KEY=VALUE` pairs out of a raw environment.
fn extract_markers(environ: &[OsString]) -> BTreeMap<&'static str, String> {
    let mut out = BTreeMap::new();
    for entry in environ {
        let entry = entry.to_string_lossy();
        let Some((key, value)) = entry.split_once('=') else {
            continue;
        };
        if let Some(known) = MARKER_KEYS.iter().find(|k| **k == key) {
            let mut value = crate::redact::strip_control(value);
            let cut = crate::redact::floor_char_boundary(&value, MAX_MARKER_LEN);
            value.truncate(cut);
            out.insert(*known, value);
        }
    }
    out
}

/// Environment keys that only ever appear in an environment block, used to recognise
/// the macOS argv overrun when a single stray entry is all we have to go on.
const WELL_KNOWN_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "SHELL",
    "TERM",
    "USER",
    "LOGNAME",
    "PWD",
    "LANG",
    "TMPDIR",
    "MANPATH",
    "SHLVL",
    "OLDPWD",
    "TERM_PROGRAM",
    "XPC_FLAGS",
    "XPC_SERVICE_NAME",
    "__CF_USER_TEXT_ENCODING",
];

fn looks_like_env_assignment(arg: &str) -> Option<&str> {
    let (key, _) = arg.split_once('=')?;
    let mut chars = key.chars();
    let first = chars.next()?;
    if !(first.is_ascii_uppercase() || first == '_') {
        return None;
    }
    if chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
        Some(key)
    } else {
        None
    }
}

/// Convert a raw command line to strings and cut off the macOS argv/env overrun.
///
/// When a macOS process rewrites its own title (`next-server (v14.2.3)`), `sysinfo`
/// reads past the real arguments into the environment block. A trailing run of
/// `UPPER_CASE=value` entries is therefore treated as environment noise when it has at
/// least two entries, or a single entry whose key is a well-known environment variable.
/// On other platforms the command line is returned unchanged apart from control
/// characters. Same rule as PortNanny/WhatThePort reading exactly `argc` strings.
#[must_use]
pub fn sanitize_cmdline(raw: &[OsString]) -> Vec<String> {
    let mut args: Vec<String> = raw
        .iter()
        .map(|a| crate::redact::strip_control(&a.to_string_lossy()))
        .collect();
    if cfg!(target_os = "macos") {
        let cut = env_suffix_start(&args);
        args.truncate(cut);
    }
    args
}

fn env_suffix_start(args: &[String]) -> usize {
    if args.len() < 2 {
        return args.len();
    }
    let mut start = args.len();
    while start > 1 {
        if looks_like_env_assignment(&args[start - 1]).is_none() {
            break;
        }
        start -= 1;
    }
    let suffix_len = args.len() - start;
    if suffix_len >= 2 {
        return start;
    }
    if suffix_len == 1 {
        if let Some(key) = looks_like_env_assignment(&args[start]) {
            if WELL_KNOWN_ENV.contains(&key) {
                return start;
            }
        }
    }
    args.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn env_suffix_with_two_entries_is_cut() {
        let args = strings(&["next-server (v14.2.3)", "STARSHIP_SHELL=zsh", "MANPATH=/x"]);
        assert_eq!(env_suffix_start(&args), 1);
    }

    #[test]
    fn single_well_known_env_entry_is_cut() {
        let args = strings(&["node", "PATH=/usr/bin"]);
        assert_eq!(env_suffix_start(&args), 1);
    }

    #[test]
    fn single_unknown_assignment_is_kept() {
        let args = strings(&["make", "FOO=bar"]);
        assert_eq!(env_suffix_start(&args), 2);
    }

    #[test]
    fn assignments_in_the_middle_are_kept() {
        let args = strings(&["env", "FOO=bar", "BAR=baz", "node", "server.js"]);
        assert_eq!(env_suffix_start(&args), 5);
    }

    #[test]
    fn markers_are_allowlisted() {
        let env = vec![
            OsString::from("CLAUDECODE=1"),
            OsString::from("CLAUDE_CODE_MESSAGING_TOKEN=secret"),
            OsString::from("PATH=/bin"),
        ];
        let markers = extract_markers(&env);
        assert_eq!(markers.get("CLAUDECODE").map(String::as_str), Some("1"));
        assert_eq!(markers.len(), 1);
    }

    #[test]
    fn marker_truncation_respects_utf8_char_boundaries() {
        // 255 ASCII bytes + a 3-byte UTF-8 char straddling MAX_MARKER_LEN (256).
        let raw = format!("TERM_PROGRAM={}€trailing", "a".repeat(MAX_MARKER_LEN - 1));
        let markers = extract_markers(&[OsString::from(raw)]);
        let val = markers.get("TERM_PROGRAM").expect("marker present");
        assert_eq!(val.len(), MAX_MARKER_LEN - 1);
        assert_eq!(val, &"a".repeat(MAX_MARKER_LEN - 1));
    }

    fn facts(pid: u32, parent: Option<u32>, started: u64) -> ProcessFacts {
        ProcessFacts {
            pid,
            parent_pid: parent,
            name: format!("p{pid}"),
            exe: None,
            cmdline: Vec::new(),
            cwd: None,
            started_at: Some(started),
            user: Some("501".into()),
            cpu_percent: 0.0,
            memory_bytes: 1,
            markers: BTreeMap::new(),
        }
    }

    #[test]
    fn descendants_walk_the_tree_and_skip_recycled_pids() {
        let table = ProcessTable::from_facts(
            vec![
                facts(10, Some(1), 100),
                facts(11, Some(10), 110),
                facts(12, Some(11), 120),
                facts(13, Some(10), 105),
                // Started before its "parent": pid 10 was recycled, not its child.
                facts(14, Some(10), 50),
                facts(20, Some(1), 100),
            ],
            10,
        );
        let mut pids: Vec<u32> = table.descendants(10).iter().map(|f| f.pid).collect();
        pids.sort_unstable();
        assert_eq!(pids, vec![11, 12, 13]);
        let got = table.descendants(12);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn collect_all_sees_this_process_without_markers_until_asked() {
        let mut system = System::new();
        let me = sysinfo::get_current_pid().expect("pid").as_u32();
        let mut table = ProcessTable::collect_all(&mut system);
        assert!(table.get(me).is_some());
        assert!(table.iter().count() > 1);
        let found = &table.get(me).expect("own facts").markers;
        assert!(found.is_empty(), "{found:?}");
        table.load_markers(&mut system, &[me]);
    }

    #[test]
    fn table_contains_current_process_and_its_parent() {
        let mut system = System::new();
        let me = sysinfo::get_current_pid().expect("pid").as_u32();
        let table = ProcessTable::collect(&mut system, &[me]);
        let facts = table.get(me).expect("own facts");
        assert_eq!(facts.pid, me);
        assert!(table.is_current_user(facts.user.as_deref()));
        if let Some(parent) = facts.parent_pid {
            assert!(table.get(parent).is_some(), "parent should be collected");
            assert_eq!(table.ancestors(me).first().map(|f| f.pid), Some(parent));
        }
    }
}
