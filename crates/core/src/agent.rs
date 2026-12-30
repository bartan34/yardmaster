//! Attribute a listener to the AI coding agent or editor that started it.
//!
//! Evidence, in order of trust: a declared owner (`YARDMASTER_OWNER`), allowlisted
//! environment markers merged from the process and its ancestors (nearest wins,
//! stopping at terminal multiplexers and init), and finally the ancestor process
//! signatures. Marker *values* are never serialised. Adapted from PortNanny
//! `AgentSignatures.swift`/`AgentAttribution.swift` (MIT), portman `ProcessAncestry.swift`
//! (MIT), WhatThePort `ScanEngine.swift` (MIT), and am-i-vibing (MIT-claimed).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::process::{ProcessFacts, ProcessTable};

/// Known agents and editors.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[allow(missing_docs)]
pub enum Agent {
    ClaudeCode,
    Codex,
    Cursor,
    GeminiCli,
    CopilotCli,
    /// Written `opencode`, the name of its CLI; `open-code` (the kebab-case default
    /// before 2026-11-16) is still read.
    #[serde(rename = "opencode", alias = "open-code")]
    OpenCode,
    Aider,
    Windsurf,
    Zed,
    VsCode,
    Conductor,
    Amp,
    Crush,
    Warp,
    /// The Claude desktop app (hosts Claude Code sessions; not itself an agent CLI).
    ClaudeDesktop,
    /// Google Antigravity (the agent IDE and its `agy` CLI).
    Antigravity,
    /// Pi (`pi-coding-agent`).
    Pi,
    QwenCode,
    KimiCode,
    Goose,
    Other(String),
}

impl Agent {
    /// Human-readable label.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::ClaudeCode => "Claude Code".into(),
            Self::Codex => "Codex".into(),
            Self::Cursor => "Cursor".into(),
            Self::GeminiCli => "Gemini CLI".into(),
            Self::CopilotCli => "Copilot CLI".into(),
            Self::OpenCode => "OpenCode".into(),
            Self::Aider => "Aider".into(),
            Self::Windsurf => "Windsurf".into(),
            Self::Zed => "Zed".into(),
            Self::VsCode => "VS Code".into(),
            Self::Conductor => "Conductor".into(),
            Self::Amp => "Amp".into(),
            Self::Crush => "Crush".into(),
            Self::Warp => "Warp".into(),
            Self::ClaudeDesktop => "Claude Desktop".into(),
            Self::Antigravity => "Antigravity".into(),
            Self::Pi => "Pi".into(),
            Self::QwenCode => "Qwen Code".into(),
            Self::KimiCode => "Kimi Code".into(),
            Self::Goose => "Goose".into(),
            Self::Other(name) => name.clone(),
        }
    }
}

/// How sure we are that an *agent* (not just an editor terminal) started the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// An autonomous agent session launched it.
    Agent,
    /// It was launched from an editor's terminal; a human may have typed the command.
    EditorTerminal,
}

/// Which evidence produced the attribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    /// `YARDMASTER_OWNER` (or `PORTNANNY_OWNER`) was set explicitly.
    Declared,
    /// Environment markers on the process or its launcher chain.
    Environment,
    /// An ancestor process is a known agent or editor.
    Ancestry,
}

/// The agent or editor that owns a listener.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentOwner {
    /// Which agent.
    pub agent: Agent,
    /// Agent session versus editor terminal.
    pub confidence: Confidence,
    /// Evidence used.
    pub evidence: Evidence,
    /// Short (8 char) session identifier, when the agent exposes one.
    pub session_id: Option<String>,
    /// PID of the agent process, when known.
    pub session_pid: Option<u32>,
    /// `Some(false)` when the agent session is known to have ended.
    pub session_alive: Option<bool>,
    /// `cli`, `claude-desktop`, and similar entry points.
    pub entrypoint: Option<String>,
}

impl AgentOwner {
    /// `true` when `other` is the same agent session as `self`.
    ///
    /// Session PIDs decide when both are known; otherwise the session ids do, and only
    /// when both are present (two unknown sessions are not the same session).
    #[must_use]
    pub fn same_session(&self, other: &AgentOwner) -> bool {
        match (self.session_pid, other.session_pid) {
            (Some(a), Some(b)) => a == b,
            _ => matches!(
                (&self.session_id, &other.session_id),
                (Some(a), Some(b)) if a == b
            ),
        }
    }
}

/// Why a listener looks abandoned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrphanReason {
    /// The working directory no longer exists (worktree removed).
    CwdDeleted,
    /// The agent session that started it has ended.
    AgentSessionEnded,
    /// Reparented to init with no known launcher; weak signal, never auto-kill on it.
    LauncherGone,
}

impl OrphanReason {
    /// Short human-readable label shared by every client.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::CwdDeleted => "cwd deleted",
            Self::AgentSessionEnded => "agent session ended",
            Self::LauncherGone => "launcher gone",
        }
    }
}

/// Processes that end the ancestor walk.
const BARRIERS: &[&str] = &[
    "tmux", "screen", "zellij", "sshd", "launchd", "systemd", "init",
];

/// Executable names of agent CLIs (exact match on the kernel name or script basename).
const AGENT_EXECUTABLES: &[(&str, Agent)] = &[
    ("claude", Agent::ClaudeCode),
    ("codex", Agent::Codex),
    ("gemini", Agent::GeminiCli),
    ("copilot", Agent::CopilotCli),
    ("opencode", Agent::OpenCode),
    ("aider", Agent::Aider),
    ("crush", Agent::Crush),
    ("amp", Agent::Amp),
    ("pi", Agent::Pi),
    ("qwen", Agent::QwenCode),
    ("kimi", Agent::KimiCode),
    ("agy", Agent::Antigravity),
    ("goose", Agent::Goose),
    ("cursor-agent", Agent::Cursor),
];

/// Lower-cased script path fragments of agents installed as packages (the script a
/// `node` launcher runs). Checked before the basename, which may be a generic
/// `index.js` or `cli.js`.
const AGENT_SCRIPTS: &[(&str, Agent)] = &[
    ("/@anthropic-ai/claude-code/", Agent::ClaudeCode),
    ("/cursor-agent/", Agent::Cursor),
    ("/pi-coding-agent/", Agent::Pi),
    ("/@qwen-code/qwen-code/", Agent::QwenCode),
    ("/kimi-code/", Agent::KimiCode),
];

/// Interpreters that may be running an agent script.
const INTERPRETERS: &[&str] = &["node", "bun", "deno", "ruby"];

/// Lower-cased, forward-slash executable path fragments of editor installs: macOS app
/// bundles first, then the usual Windows (`%LOCALAPPDATA%\Programs`, `Program Files`)
/// and Linux (`/usr/share`, `/opt`, snap, AppImage mount) locations.
const EDITOR_BUNDLES: &[(&str, Agent)] = &[
    ("/cursor.app/", Agent::Cursor),
    ("/antigravity.app/", Agent::Antigravity),
    ("/visual studio code.app/", Agent::VsCode),
    ("/windsurf.app/", Agent::Windsurf),
    ("/zed.app/", Agent::Zed),
    ("/programs/cursor/cursor.exe", Agent::Cursor),
    ("/opt/cursor/", Agent::Cursor),
    ("/usr/share/cursor/", Agent::Cursor),
    ("/.mount_cursor", Agent::Cursor),
    ("/programs/antigravity/antigravity.exe", Agent::Antigravity),
    ("/usr/share/antigravity/", Agent::Antigravity),
    ("/opt/antigravity/", Agent::Antigravity),
    ("/microsoft vs code/code", Agent::VsCode),
    ("/microsoft vs code insiders/code", Agent::VsCode),
    ("/usr/share/code/", Agent::VsCode),
    ("/usr/share/code-insiders/", Agent::VsCode),
    ("/opt/visual studio code/", Agent::VsCode),
    ("/snap/code/", Agent::VsCode),
    ("/programs/windsurf/windsurf.exe", Agent::Windsurf),
    ("/windsurf/windsurf.exe", Agent::Windsurf),
    ("/usr/share/windsurf/", Agent::Windsurf),
    ("/opt/windsurf/", Agent::Windsurf),
    ("/programs/zed/zed.exe", Agent::Zed),
    ("/usr/lib/zed/", Agent::Zed),
    ("/opt/zed/", Agent::Zed),
    ("com.conductor.app", Agent::Conductor),
];

/// Maximum ancestor hops searched for environment markers.
const MARKER_HOPS: usize = 10;

fn is_barrier(facts: &ProcessFacts) -> bool {
    facts.pid <= 1 || BARRIERS.contains(&facts.exe_basename().as_str())
}

fn short(id: &str) -> String {
    id.chars().take(8).collect()
}

/// Merge markers from the listener and its launcher chain; nearest value wins.
fn merged_markers(table: &ProcessTable, pid: u32) -> BTreeMap<&'static str, &str> {
    let mut out = BTreeMap::new();
    let Some(own) = table.get(pid) else {
        return out;
    };
    let chain = std::iter::once(own).chain(table.ancestors(pid).into_iter().take(MARKER_HOPS));
    for facts in chain {
        for (key, value) in &facts.markers {
            out.entry(*key).or_insert(value.as_str());
        }
        if is_barrier(facts) {
            break;
        }
    }
    out
}

fn from_markers(markers: &BTreeMap<&'static str, &str>) -> Option<AgentOwner> {
    let get = |k: &str| markers.get(k).copied();
    let owner = |agent: Agent, confidence: Confidence| AgentOwner {
        agent,
        confidence,
        evidence: Evidence::Environment,
        session_id: None,
        session_pid: None,
        session_alive: None,
        entrypoint: None,
    };

    if let Some(name) = get("YARDMASTER_OWNER").or_else(|| get("PORTNANNY_OWNER")) {
        let mut o = owner(Agent::Other(name.to_owned()), Confidence::Agent);
        o.evidence = Evidence::Declared;
        o.session_id = get("YARDMASTER_SESSION")
            .or_else(|| get("PORTNANNY_SESSION"))
            .map(short);
        return Some(o);
    }
    if get("CLAUDECODE") == Some("1") {
        let mut o = owner(Agent::ClaudeCode, Confidence::Agent);
        o.session_id = get("CLAUDE_CODE_SESSION_ID").map(short);
        o.session_pid = get("CLAUDE_PID").and_then(|p| p.parse().ok());
        o.entrypoint = get("CLAUDE_CODE_ENTRYPOINT").map(str::to_owned);
        return Some(o);
    }
    if let Some(thread) = get("CODEX_THREAD_ID") {
        let mut o = owner(Agent::Codex, Confidence::Agent);
        o.session_id = Some(short(thread));
        return Some(o);
    }
    if get("CODEX_SANDBOX").is_some() {
        return Some(owner(Agent::Codex, Confidence::Agent));
    }
    if get("CURSOR_AGENT") == Some("1") {
        return Some(owner(Agent::Cursor, Confidence::Agent));
    }
    if get("GEMINI_CLI") == Some("1") {
        return Some(owner(Agent::GeminiCli, Confidence::Agent));
    }
    if ["OPENCODE", "OPENCODE_BIN_PATH", "OPENCODE_SERVER"]
        .iter()
        .any(|k| get(k).is_some())
    {
        return Some(owner(Agent::OpenCode, Confidence::Agent));
    }
    if let Some(thread) = get("AMP_CURRENT_THREAD_ID") {
        let mut o = owner(Agent::Amp, Confidence::Agent);
        o.session_id = Some(short(thread));
        return Some(o);
    }
    if get("CRUSH") == Some("1")
        || get("AGENT") == Some("crush")
        || get("AI_AGENT") == Some("crush")
    {
        return Some(owner(Agent::Crush, Confidence::Agent));
    }
    if get("AGENT") == Some("amp") {
        return Some(owner(Agent::Amp, Confidence::Agent));
    }
    if get("AGENT") == Some("goose") {
        return Some(owner(Agent::Goose, Confidence::Agent));
    }
    if let Some(run) = get("OZ_RUN_ID") {
        let mut o = owner(Agent::Warp, Confidence::Agent);
        o.session_id = Some(short(run));
        return Some(o);
    }
    if get("AUGMENT_AGENT") == Some("1") {
        return Some(owner(Agent::Other("Auggie".into()), Confidence::Agent));
    }
    if get("QWEN_CODE") == Some("1") {
        return Some(owner(Agent::QwenCode, Confidence::Agent));
    }
    if get("PI_CODING_AGENT") == Some("true") {
        return Some(owner(Agent::Pi, Confidence::Agent));
    }
    if let Some(workspace) = get("CONDUCTOR_WORKSPACE_NAME") {
        let mut o = owner(Agent::Conductor, Confidence::Agent);
        o.session_id = Some(short(workspace));
        return Some(o);
    }
    editor_from_markers(markers)
}

/// Editor-terminal markers: weaker evidence than agent markers.
fn editor_from_markers(markers: &BTreeMap<&'static str, &str>) -> Option<AgentOwner> {
    let get = |k: &str| markers.get(k).copied();
    let owner = |agent: Agent, confidence: Confidence| AgentOwner {
        agent,
        confidence,
        evidence: Evidence::Environment,
        session_id: None,
        session_pid: None,
        session_alive: None,
        entrypoint: None,
    };
    if get("CURSOR_TRACE_ID").is_some() {
        return Some(owner(Agent::Cursor, Confidence::EditorTerminal));
    }
    if get("CODEIUM_EDITOR_APP_ROOT").is_some() {
        return Some(owner(Agent::Windsurf, Confidence::EditorTerminal));
    }
    match get("TERM_PROGRAM") {
        Some("vscode") => {
            let askpass = get("VSCODE_GIT_ASKPASS_MAIN")
                .or_else(|| get("VSCODE_GIT_ASKPASS_NODE"))
                .unwrap_or("")
                .to_ascii_lowercase();
            let agent = if askpass.contains("/cursor.app/") || askpass.contains("\\cursor\\") {
                Agent::Cursor
            } else if askpass.contains("windsurf") {
                Agent::Windsurf
            } else if askpass.contains("trae") {
                Agent::Other("Trae".into())
            } else {
                Agent::VsCode
            };
            Some(owner(agent, Confidence::EditorTerminal))
        }
        Some("zed") => Some(owner(Agent::Zed, Confidence::EditorTerminal)),
        _ => None,
    }
}

/// Which agent or editor this process *is*, judged by its executable, its script
/// argument (for `node`/`python` launchers), or its app bundle. Used for ancestry,
/// liveness, and finding live agent processes.
#[must_use]
pub fn signature(facts: &ProcessFacts) -> Option<(Agent, Confidence)> {
    let path = facts
        .exe
        .as_ref()
        .map(|p| p.to_string_lossy().replace('\\', "/").to_ascii_lowercase())
        .unwrap_or_default();
    // The desktop app's main binary is also called "Claude"; Claude Code's native
    // binary lives in its own `claude.app` under `…/claude-code/<version>/`.
    if is_claude_desktop(&path) {
        return Some((Agent::ClaudeDesktop, Confidence::EditorTerminal));
    }
    let exe = facts.exe_basename();
    let exe = exe.strip_suffix(".exe").unwrap_or(&exe);
    if let Some((_, agent)) = AGENT_EXECUTABLES.iter().find(|(name, _)| *name == exe) {
        return Some((agent.clone(), Confidence::Agent));
    }
    if INTERPRETERS.contains(&exe) || exe.starts_with("python") {
        for arg in facts.cmdline.iter().skip(1) {
            let lower = arg.replace('\\', "/").to_ascii_lowercase();
            if let Some((_, agent)) = AGENT_SCRIPTS.iter().find(|(f, _)| lower.contains(f)) {
                return Some((agent.clone(), Confidence::Agent));
            }
            if !lower.contains('/') {
                continue;
            }
            let base = lower.rsplit('/').next().unwrap_or("");
            let base = base
                .strip_suffix(".js")
                .or_else(|| base.strip_suffix(".mjs"))
                .or_else(|| base.strip_suffix(".cjs"))
                .or_else(|| base.strip_suffix(".py"))
                .unwrap_or(base);
            if let Some((_, agent)) = AGENT_EXECUTABLES.iter().find(|(name, _)| *name == base) {
                return Some((agent.clone(), Confidence::Agent));
            }
        }
    }
    EDITOR_BUNDLES
        .iter()
        .find(|(fragment, _)| path.contains(fragment))
        .map(|(_, agent)| (agent.clone(), Confidence::EditorTerminal))
}

/// `path` is lower-cased with forward slashes.
fn is_claude_desktop(path: &str) -> bool {
    (path.contains("/claude.app/contents/") && !path.contains("/claude-code/"))
        || path.contains("/anthropicclaude/")
}

fn from_ancestry(table: &ProcessTable, pid: u32) -> Option<AgentOwner> {
    let mut editor: Option<AgentOwner> = None;
    for facts in table.ancestors(pid) {
        if is_barrier(facts) {
            break;
        }
        if let Some((agent, confidence)) = signature(facts) {
            let owner = AgentOwner {
                agent,
                confidence,
                evidence: Evidence::Ancestry,
                session_id: None,
                session_pid: Some(facts.pid),
                session_alive: Some(true),
                entrypoint: None,
            };
            if confidence == Confidence::Agent {
                return Some(owner);
            }
            editor.get_or_insert(owner);
        }
    }
    editor
}

/// Session PIDs referenced by markers that must be present in the table before
/// [`attribute`] can judge liveness. Call `ProcessTable::ensure` with the result.
#[must_use]
pub fn referenced_pids(table: &ProcessTable, pid: u32) -> Vec<u32> {
    merged_markers(table, pid)
        .get("CLAUDE_PID")
        .and_then(|p| p.parse().ok())
        .into_iter()
        .collect()
}

/// Attribute the listener `pid` to an agent or editor, if any.
#[must_use]
pub fn attribute(table: &ProcessTable, pid: u32) -> Option<AgentOwner> {
    let markers = merged_markers(table, pid);
    let env = from_markers(&markers);
    let ancestry = from_ancestry(table, pid);

    let mut owner = match (env, ancestry) {
        (Some(e), Some(a)) if e.confidence == Confidence::Agent => AgentOwner {
            session_pid: e.session_pid.or(a.session_pid),
            ..e
        },
        (Some(e), Some(a)) => {
            if a.confidence == Confidence::Agent {
                a
            } else {
                e
            }
        }
        (Some(e), None) => e,
        (None, Some(a)) => a,
        (None, None) => return None,
    };

    if owner.confidence == Confidence::Agent {
        owner.session_alive = owner.session_pid.map(|spid| {
            table
                .get(spid)
                .and_then(signature)
                .is_some_and(|(agent, _)| agent == owner.agent)
        });
    }
    Some(owner)
}

/// Decide whether a listener looks orphaned.
#[must_use]
pub fn orphan_reason(
    cwd_exists: bool,
    owner: Option<&AgentOwner>,
    parent_pid: Option<u32>,
    parent_is_init: bool,
    is_dev: bool,
) -> Option<OrphanReason> {
    if !cwd_exists {
        return Some(OrphanReason::CwdDeleted);
    }
    if owner.is_some_and(|o| o.session_alive == Some(false)) {
        return Some(OrphanReason::AgentSessionEnded);
    }
    if owner.is_none() && is_dev && (parent_pid == Some(1) || parent_is_init) {
        return Some(OrphanReason::LauncherGone);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn facts(
        pid: u32,
        parent: Option<u32>,
        name: &str,
        cmd: &[&str],
        markers: &[(&'static str, &str)],
    ) -> ProcessFacts {
        ProcessFacts {
            pid,
            parent_pid: parent,
            name: name.to_owned(),
            exe: Some(PathBuf::from(format!("/usr/bin/{name}"))),
            cmdline: cmd.iter().map(|s| (*s).to_owned()).collect(),
            cwd: None,
            started_at: Some(1),
            user: Some("501".into()),
            cpu_percent: 0.0,
            memory_bytes: 0,
            markers: markers.iter().map(|(k, v)| (*k, (*v).to_owned())).collect(),
        }
    }

    fn table(all: Vec<ProcessFacts>) -> ProcessTable {
        ProcessTable::from_facts(all, 999)
    }

    #[test]
    fn editors_by_windows_and_linux_install_paths() {
        for (exe, agent) in [
            (
                r"C:\Users\me\AppData\Local\Programs\cursor\Cursor.exe",
                Agent::Cursor,
            ),
            (
                r"C:\Program Files\Microsoft VS Code\Code.exe",
                Agent::VsCode,
            ),
            ("/usr/share/code/code", Agent::VsCode),
            ("/opt/Windsurf/windsurf", Agent::Windsurf),
            (
                r"C:\Users\me\AppData\Local\Programs\Zed\zed.exe",
                Agent::Zed,
            ),
            ("/usr/lib/zed/zed-editor", Agent::Zed),
        ] {
            let mut f = facts(1, None, "x", &["x"], &[]);
            f.exe = Some(PathBuf::from(exe));
            assert_eq!(
                signature(&f),
                Some((agent, Confidence::EditorTerminal)),
                "{exe}"
            );
        }
    }

    #[test]
    fn claude_desktop_is_a_host_not_claude_code() {
        let mut desktop = facts(1, None, "Claude", &["Claude"], &[]);
        desktop.exe = Some(PathBuf::from(
            "/Applications/Claude.app/Contents/MacOS/Claude",
        ));
        assert_eq!(
            signature(&desktop),
            Some((Agent::ClaudeDesktop, Confidence::EditorTerminal))
        );
        let mut native = facts(2, None, "claude", &["claude"], &[]);
        native.exe = Some(PathBuf::from(
            "/Users/u/Library/Application Support/Claude/claude-code/2.1.286/f2/claude.app/Contents/MacOS/claude",
        ));
        assert_eq!(
            signature(&native),
            Some((Agent::ClaudeCode, Confidence::Agent))
        );
        let mut windows = facts(3, None, "claude.exe", &["claude.exe"], &[]);
        windows.exe = Some(PathBuf::from(
            r"C:\Users\u\AppData\Local\AnthropicClaude\app-1.0\claude.exe",
        ));
        assert_eq!(signature(&windows).map(|s| s.0), Some(Agent::ClaudeDesktop));
    }

    #[test]
    fn claude_markers_on_parent_attribute_child_with_session() {
        let t = table(vec![
            facts(10, Some(9), "next-server", &["next-server (v14)"], &[]),
            facts(
                9,
                Some(8),
                "npm",
                &["npm", "run", "dev"],
                &[
                    ("CLAUDECODE", "1"),
                    ("CLAUDE_CODE_SESSION_ID", "abcdefgh-1234"),
                    ("CLAUDE_PID", "8"),
                ],
            ),
            facts(8, Some(1), "claude", &["claude"], &[]),
        ]);
        let owner = attribute(&t, 10).expect("owner");
        assert_eq!(owner.agent, Agent::ClaudeCode);
        assert_eq!(owner.confidence, Confidence::Agent);
        assert_eq!(owner.evidence, Evidence::Environment);
        assert_eq!(owner.session_id.as_deref(), Some("abcdefgh"));
        assert_eq!(owner.session_pid, Some(8));
        assert_eq!(owner.session_alive, Some(true));
    }

    #[test]
    fn ended_session_is_detected_by_pid_reuse_or_absence() {
        let t = table(vec![
            facts(
                10,
                Some(1),
                "node",
                &["node", "server.js"],
                &[("CLAUDECODE", "1"), ("CLAUDE_PID", "77")],
            ),
            facts(77, Some(1), "vim", &["vim"], &[]),
        ]);
        let owner = attribute(&t, 10).expect("owner");
        assert_eq!(owner.session_alive, Some(false));
        assert_eq!(
            orphan_reason(true, Some(&owner), Some(1), true, true),
            Some(OrphanReason::AgentSessionEnded)
        );
    }

    #[test]
    fn ancestry_recognises_npm_installed_agent_script() {
        let t = table(vec![
            facts(10, Some(9), "node", &["node", "server.js"], &[]),
            facts(
                9,
                Some(1),
                "node",
                &[
                    "node",
                    "/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js",
                ],
                &[],
            ),
        ]);
        let owner = attribute(&t, 10).expect("owner");
        assert_eq!(owner.agent, Agent::ClaudeCode);
        assert_eq!(owner.evidence, Evidence::Ancestry);
        assert_eq!(owner.session_pid, Some(9));
    }

    #[test]
    fn new_agent_clis_are_recognised() {
        let cases: [(&str, &[&str], Agent); 7] = [
            ("pi", &["pi"], Agent::Pi),
            ("qwen", &["qwen"], Agent::QwenCode),
            ("kimi", &["kimi"], Agent::KimiCode),
            ("agy", &["agy"], Agent::Antigravity),
            ("cursor-agent", &["cursor-agent"], Agent::Cursor),
            (
                "node",
                &["node", "/opt/lib/node_modules/@qwen-code/qwen-code/cli.js"],
                Agent::QwenCode,
            ),
            (
                "node",
                &[
                    "node",
                    "/opt/lib/node_modules/@earendil-works/pi-coding-agent/dist/cli.js",
                ],
                Agent::Pi,
            ),
        ];
        for (name, cmd, agent) in cases {
            let f = facts(5, Some(1), name, cmd, &[]);
            assert_eq!(
                signature(&f),
                Some((agent, Confidence::Agent)),
                "{name} {cmd:?}"
            );
        }
        // The Antigravity and Cursor editors host terminals; they are not sessions.
        let mut editor = facts(6, Some(1), "Antigravity", &["Antigravity"], &[]);
        editor.exe = Some(PathBuf::from(
            "/Applications/Antigravity.app/Contents/MacOS/Antigravity",
        ));
        assert_eq!(
            signature(&editor),
            Some((Agent::Antigravity, Confidence::EditorTerminal))
        );
        // A program that merely contains an agent's name is not that agent.
        assert_eq!(signature(&facts(7, Some(1), "pip", &["pip"], &[])), None);
    }

    #[test]
    fn editor_terminal_is_weaker_than_agent() {
        let t = table(vec![
            facts(
                10,
                Some(9),
                "node",
                &["node"],
                &[
                    ("TERM_PROGRAM", "vscode"),
                    ("VSCODE_GIT_ASKPASS_MAIN", "/Applications/Cursor.app/x"),
                ],
            ),
            facts(9, Some(1), "zsh", &["zsh"], &[]),
        ]);
        let owner = attribute(&t, 10).expect("owner");
        assert_eq!(owner.agent, Agent::Cursor);
        assert_eq!(owner.confidence, Confidence::EditorTerminal);
        assert!(orphan_reason(true, Some(&owner), Some(9), false, true).is_none());
    }

    #[test]
    fn markers_are_not_read_through_tmux() {
        let t = table(vec![
            facts(10, Some(9), "node", &["node"], &[]),
            facts(9, Some(8), "tmux", &["tmux"], &[]),
            facts(8, Some(1), "zsh", &["zsh"], &[("CLAUDECODE", "1")]),
        ]);
        assert!(attribute(&t, 10).is_none());
    }

    #[test]
    fn pid_one_alone_is_only_a_weak_orphan_hint() {
        assert_eq!(
            orphan_reason(true, None, Some(1), true, true),
            Some(OrphanReason::LauncherGone)
        );
        assert!(orphan_reason(true, None, Some(1), true, false).is_none());
        assert_eq!(
            orphan_reason(false, None, Some(5), false, false),
            Some(OrphanReason::CwdDeleted)
        );
    }

    #[test]
    fn goose_marker_is_read_after_the_session_is_gone() {
        let t = table(vec![facts(
            10,
            Some(1),
            "node",
            &["node"],
            &[("AGENT", "goose")],
        )]);
        let owner = attribute(&t, 10).unwrap();
        assert_eq!(owner.agent, Agent::Goose);
        assert_eq!(owner.confidence, Confidence::Agent);
        assert_eq!(owner.evidence, Evidence::Environment);
    }

    #[test]
    fn goose_is_matched_by_its_exact_name() {
        let goose = facts(7, Some(1), "goose", &["goose", "session"], &[]);
        assert_eq!(signature(&goose), Some((Agent::Goose, Confidence::Agent)));
        let goosefs = facts(7, Some(1), "goosefs", &["goosefs"], &[]);
        assert_eq!(signature(&goosefs), None);
        assert_eq!(serde_json::to_string(&Agent::Goose).unwrap(), r#""goose""#);
    }

    #[test]
    fn opencode_is_written_as_its_cli_name_and_the_old_id_still_reads() {
        assert_eq!(
            serde_json::to_string(&Agent::OpenCode).unwrap(),
            r#""opencode""#
        );
        for id in [r#""opencode""#, r#""open-code""#] {
            assert_eq!(serde_json::from_str::<Agent>(id).unwrap(), Agent::OpenCode);
        }
        assert_eq!(
            serde_json::to_string(&Agent::CopilotCli).unwrap(),
            r#""copilot-cli""#
        );
    }
}
