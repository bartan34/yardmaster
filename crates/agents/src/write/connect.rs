//! Connect Yardmaster's own MCP server to the agents on this machine, and disconnect it.
//!
//! Connecting is an [`McpCopyPlan`] whose source is built from the binary that serves
//! MCP (`yardmaster-mcp`, or the app binary with `--mcp`) instead of read from an
//! agent's file; it is planned, applied, and verified exactly like a copy, through each
//! vendor's own `mcp add`.
//!
//! Disconnecting runs the vendor's own `mcp remove`, and only for an entry that starts
//! Yardmaster ([`is_self_entry`]): this is the one path that removes an MCP server, and
//! it never removes anyone else's. Agents without such a command are refused with the
//! place to remove it by hand. The dry run lists each removal; applying re-reads the
//! configuration, checks that the entry is still Yardmaster's, runs the command, and
//! reads again to confirm it is gone.

use std::path::{Path, PathBuf};

use serde::Serialize;
use yardmaster_core::Agent;

use super::cli::{self, Invocation};
use super::mcp::{
    claude_env, dedup, gemini_home, installed, plan_for, user_level, McpCopyPlan, MCP_AGENTS,
};
use super::{Applied, Outcome, PlanKind, Planned, WriteReport};
use crate::config::{inventory, ConfigRoots, Inventory, McpServer, Scope, Transport};
use crate::error::{Error, Result};

/// The name Yardmaster's server is added under.
pub const SELF_SERVER_NAME: &str = "yardmaster";

/// The argument that makes the app binary serve MCP on stdio instead of opening a window.
pub const MCP_FLAG: &str = "--mcp";

/// How an agent starts Yardmaster's MCP server: an absolute program and its arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SelfCommand {
    /// The binary.
    pub program: PathBuf,
    /// Its arguments (`--mcp` for the app binary, none for `yardmaster-mcp`).
    pub args: Vec<String>,
}

impl SelfCommand {
    /// The standalone `yardmaster-mcp` binary.
    #[must_use]
    pub fn standalone(program: PathBuf) -> Self {
        Self {
            program,
            args: Vec::new(),
        }
    }

    /// The app binary in MCP mode.
    #[must_use]
    pub fn app(program: PathBuf) -> Self {
        Self {
            program,
            args: vec![MCP_FLAG.to_owned()],
        }
    }

    /// The command line as one string, for showing.
    #[must_use]
    pub fn display(&self) -> String {
        self.transport().label()
    }

    fn transport(&self) -> Transport {
        Transport::Stdio {
            command: self.program.to_string_lossy().into_owned(),
            args: self.args.clone(),
        }
    }

    /// Why agents cannot be pointed at this binary, if they cannot: a path that is not
    /// absolute or not a file, or a copy macOS or a disk image will take away.
    #[must_use]
    pub fn problem(&self) -> Option<String> {
        let shown = self.program.display();
        if !self.program.is_absolute() {
            return Some(format!("{shown} is not an absolute path"));
        }
        if !self.program.is_file() {
            return Some(format!("{shown} does not exist"));
        }
        let text = self.program.to_string_lossy();
        if text.contains("/AppTranslocation/") {
            return Some(
                "macOS is running Yardmaster from a temporary copy; move it to Applications, \
                 open it from there, and connect again"
                    .to_owned(),
            );
        }
        if text.starts_with("/Volumes/") {
            return Some(
                "Yardmaster is running from a disk image; copy it to Applications, open it \
                 from there, and connect again"
                    .to_owned(),
            );
        }
        if text.contains("/.mount_") {
            return Some(
                "this is the AppImage's temporary mount; the path of the .AppImage file is \
                 needed (APPIMAGE)"
                    .to_owned(),
            );
        }
        None
    }

    /// The entry agents get, as if read from a file (also what a health check starts).
    #[must_use]
    pub fn entry(&self) -> McpServer {
        let transport = self.transport();
        McpServer {
            agent: Agent::Other("Yardmaster".to_owned()),
            name: SELF_SERVER_NAME.to_owned(),
            scope: Scope::User,
            project: None,
            source: PathBuf::new(),
            identity: transport.identity(),
            transport,
            enabled: true,
            env_keys: Vec::new(),
            has_secrets: false,
        }
    }
}

/// Whether an MCP entry starts Yardmaster's server, whichever install it points at:
/// `yardmaster-mcp` with no arguments, or a Yardmaster app binary (`yardmaster-app`,
/// `Yardmaster.exe`, `Yardmaster_0.1.0_amd64.AppImage`, …) with exactly `--mcp`.
#[must_use]
pub fn is_self_entry(server: &McpServer) -> bool {
    let Transport::Stdio { command, args } = &server.transport else {
        return false;
    };
    let file = command.rsplit(['/', '\\']).next().unwrap_or(command);
    let lower = file.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    if stem == "yardmaster-mcp" {
        return args.is_empty();
    }
    stem.starts_with("yardmaster") && args.len() == 1 && args[0] == MCP_FLAG
}

/// Whether Yardmaster's server is set up for one agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SelfState {
    /// A user-level entry starts Yardmaster from a binary that exists.
    Connected,
    /// A user-level entry starts Yardmaster from a binary that is gone (moved or
    /// uninstalled); disconnect and connect again.
    Broken,
    /// A different server uses the name `yardmaster`.
    Taken,
    /// Not set up.
    Missing,
}

/// Yardmaster's server and one installed agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SelfConnection {
    /// The agent.
    pub agent: Agent,
    /// Set up or not.
    pub state: SelfState,
    /// The entry's name (connected, broken, taken).
    pub name: Option<String>,
    /// The entry's command line (connected, broken, taken).
    pub command: Option<String>,
    /// The file the entry is in.
    pub file: Option<PathBuf>,
    /// Yardmaster can add the entry with the agent's own `mcp add`.
    pub can_add: bool,
    /// Yardmaster can remove the entry with the agent's own `mcp remove`.
    pub can_remove: bool,
    /// Where to add or remove it by hand, for what the agent has no command for.
    pub manual: Option<String>,
}

/// Where each installed agent stands with Yardmaster's server. Reads files only.
#[must_use]
pub fn self_status(roots: &ConfigRoots) -> Vec<SelfConnection> {
    let inv = inventory(roots, &[]);
    status_with(roots, &inv, &|name| cli::find(name, &roots.home))
}

fn status_with(
    roots: &ConfigRoots,
    inv: &Inventory,
    find: &dyn Fn(&str) -> Option<PathBuf>,
) -> Vec<SelfConnection> {
    MCP_AGENTS
        .iter()
        .filter(|a| installed(a, roots))
        .map(|agent| {
            let own = user_level(inv, agent).find(|s| is_self_entry(s));
            let taken = user_level(inv, agent).find(|s| s.name == SELF_SERVER_NAME);
            let (state, entry) = match (own, taken) {
                (Some(s), _) if command_exists(s, find) => (SelfState::Connected, Some(s)),
                (Some(s), _) => (SelfState::Broken, Some(s)),
                (None, Some(s)) => (SelfState::Taken, Some(s)),
                (None, None) => (SelfState::Missing, None),
            };
            SelfConnection {
                agent: agent.clone(),
                state,
                name: entry.map(|s| s.name.clone()),
                command: entry.map(|s| s.transport.label()),
                file: entry.map(|s| s.source.clone()),
                can_add: add_supported(agent),
                can_remove: remove_binary(agent).is_some(),
                manual: manual_place(agent).map(str::to_owned),
            }
        })
        .collect()
}

/// The program an entry starts exists: an absolute path that is a file, or a bare
/// name found on `PATH` or in the usual install folders.
fn command_exists(server: &McpServer, find: &dyn Fn(&str) -> Option<PathBuf>) -> bool {
    let Transport::Stdio { command, .. } = &server.transport else {
        return false;
    };
    if command.contains('/') || command.contains('\\') {
        Path::new(command).is_file()
    } else {
        find(command).is_some()
    }
}

/// Plan adding Yardmaster's server to the agents in `to` (every installed agent that
/// does not have it when empty). Reads files and looks up the vendor CLIs; writes
/// nothing. Apply it with [`super::apply_mcp_copy`].
///
/// # Errors
///
/// [`Error::Invalid`] when agents cannot be pointed at `server` (see
/// [`SelfCommand::problem`]).
pub fn plan_mcp_connect(
    roots: &ConfigRoots,
    server: &SelfCommand,
    to: &[Agent],
) -> Result<McpCopyPlan> {
    connect_with(roots, server, to, &|name| cli::find(name, &roots.home))
}

fn connect_with(
    roots: &ConfigRoots,
    server: &SelfCommand,
    to: &[Agent],
    find: &dyn Fn(&str) -> Option<PathBuf>,
) -> Result<McpCopyPlan> {
    if let Some(problem) = server.problem() {
        return Err(Error::Invalid(problem));
    }
    let inv = inventory(roots, &[]);
    let targets = if to.is_empty() {
        let status = status_with(roots, &inv, find);
        status
            .into_iter()
            .filter(|c| c.state != SelfState::Connected)
            .map(|c| c.agent)
            .collect()
    } else {
        dedup(to)
    };
    let source = server.entry();
    let mut plan = plan_for(roots, &[], &inv, source.clone(), &targets, find, true);
    // An entry that starts another install of Yardmaster is not "a different server
    // named yardmaster": say what it is and how to replace it.
    plan.retarget(|step| {
        if step.kind == PlanKind::Skip {
            return None;
        }
        let old = user_level(&inv, &step.agent)
            .find(|s| is_self_entry(s) && s.identity != source.identity)?;
        Some(Planned::new(
            &step.agent,
            SELF_SERVER_NAME,
            PlanKind::Refuse,
            format!(
                "{} already starts Yardmaster as {} ({}); disconnect it first",
                step.agent.label(),
                old.name,
                old.transport.label()
            ),
        ))
    });
    Ok(plan)
}

/// Whether the agent has an `mcp add` command ([`super::mcp`] runs it).
fn add_supported(agent: &Agent) -> bool {
    matches!(
        agent,
        Agent::ClaudeCode
            | Agent::Codex
            | Agent::OpenCode
            | Agent::GeminiCli
            | Agent::QwenCode
            | Agent::Pi
    )
}

/// The vendor command that removes a server, for agents that have one.
fn remove_binary(agent: &Agent) -> Option<&'static str> {
    match agent {
        Agent::ClaudeCode => Some("claude"),
        Agent::Codex => Some("codex"),
        Agent::GeminiCli => Some("gemini"),
        Agent::QwenCode => Some("qwen"),
        _ => None,
    }
}

/// Where the user adds or removes a server by hand, for agents without a command.
fn manual_place(agent: &Agent) -> Option<&'static str> {
    match agent {
        Agent::OpenCode => Some("the \"mcp\" section of opencode.json"),
        Agent::Pi => Some("Pi's mcp.json"),
        Agent::Cursor => Some("Cursor Settings → MCP"),
        Agent::KimiCode => Some("Kimi Code's mcp.json"),
        Agent::Antigravity => Some("Antigravity's MCP settings"),
        _ => None,
    }
}

/// The dry run of removing Yardmaster's server. Built only by [`plan_mcp_disconnect`];
/// applied only by [`apply_mcp_disconnect`].
#[derive(Debug, Clone, Serialize)]
pub struct McpRemovePlan {
    steps: Vec<Planned>,
    #[serde(skip)]
    runs: Vec<Option<Invocation>>,
    /// The entry each write step removes, to re-check before running.
    #[serde(skip)]
    entries: Vec<Option<McpServer>>,
    #[serde(skip)]
    roots: ConfigRoots,
}

impl McpRemovePlan {
    /// One step per entry (or per agent with nothing to remove), in agent order.
    #[must_use]
    pub fn steps(&self) -> &[Planned] {
        &self.steps
    }

    /// How many steps remove something.
    #[must_use]
    pub fn writes(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| s.kind == PlanKind::Write)
            .count()
    }
}

/// Plan removing Yardmaster's server from the agents in `to` (every installed agent
/// that has it when empty). Only user-level entries that start Yardmaster are
/// removed. Reads files and looks up the vendor CLIs; writes nothing.
#[must_use]
pub fn plan_mcp_disconnect(roots: &ConfigRoots, to: &[Agent]) -> McpRemovePlan {
    disconnect_with(roots, to, &|name| cli::find(name, &roots.home))
}

fn disconnect_with(
    roots: &ConfigRoots,
    to: &[Agent],
    find: &dyn Fn(&str) -> Option<PathBuf>,
) -> McpRemovePlan {
    let inv = inventory(roots, &[]);
    let targets: Vec<Agent> = if to.is_empty() {
        MCP_AGENTS
            .iter()
            .filter(|a| user_level(&inv, a).any(is_self_entry))
            .cloned()
            .collect()
    } else {
        dedup(to)
    };
    let mut plan = McpRemovePlan {
        steps: Vec::new(),
        runs: Vec::new(),
        entries: Vec::new(),
        roots: roots.clone(),
    };
    for agent in &targets {
        let own: Vec<&McpServer> = user_level(&inv, agent)
            .filter(|s| is_self_entry(s))
            .collect();
        let mut push = |step: Planned, run: Option<Invocation>, entry: Option<McpServer>| {
            plan.steps.push(step);
            plan.runs.push(run);
            plan.entries.push(entry);
        };
        if own.is_empty() {
            let why = if installed(agent, roots) {
                "not connected"
            } else {
                "not installed here"
            };
            push(
                Planned::new(agent, SELF_SERVER_NAME, PlanKind::Skip, why),
                None,
                None,
            );
            continue;
        }
        for entry in own {
            let (step, run) = remove_step(agent, entry, roots, find);
            push(step, run, Some(entry.clone()));
        }
    }
    plan
}

fn remove_step(
    agent: &Agent,
    entry: &McpServer,
    roots: &ConfigRoots,
    find: &dyn Fn(&str) -> Option<PathBuf>,
) -> (Planned, Option<Invocation>) {
    let name = entry.name.as_str();
    let refuse = |why: String| (Planned::new(agent, name, PlanKind::Refuse, why), None);
    if !crate::write::mcp::valid_name(name) {
        return refuse(format!(
            "the server name {name:?} is not safe on a command line; remove it by hand from {}",
            entry.source.display()
        ));
    }
    let Some(binary) = remove_binary(agent) else {
        let place = manual_place(agent).unwrap_or("its configuration");
        return refuse(format!(
            "{} has no command that removes a server; remove {name} from {place} ({})",
            agent.label(),
            entry.source.display()
        ));
    };
    let Some(program) = find(binary) else {
        return refuse(format!(
            "`{binary}` was not found on PATH or in the usual install folders"
        ));
    };
    match remove_invocation(agent, name, roots, program) {
        Some(run) => (
            Planned::new(agent, name, PlanKind::Write, run.display()),
            Some(run),
        ),
        None => refuse(format!(
            "{}'s configuration folder is not known",
            agent.label()
        )),
    }
}

/// The command that removes the user-level server `name` from `agent`, with the
/// environment that makes it edit the file Yardmaster read.
fn remove_invocation(
    agent: &Agent,
    name: &str,
    roots: &ConfigRoots,
    program: PathBuf,
) -> Option<Invocation> {
    let mut args: Vec<String> = vec!["mcp".into(), "remove".into()];
    let mut env: Vec<(String, Option<PathBuf>)> = Vec::new();
    match agent {
        Agent::ClaudeCode => {
            env.push(claude_env(roots)?);
            args.extend(["--scope".into(), "user".into()]);
        }
        Agent::Codex => env.push(("CODEX_HOME".into(), Some(roots.codex.clone()?))),
        Agent::GeminiCli => {
            env.push(("GEMINI_CLI_HOME".into(), Some(gemini_home(roots)?)));
            // Without `--scope user` Gemini CLI looks in the project's settings.
            args.extend(["--scope".into(), "user".into()]);
        }
        Agent::QwenCode => {
            let dir = roots.qwen.as_ref().filter(|d| d.is_absolute())?;
            env.push(("QWEN_HOME".into(), Some(dir.clone())));
            args.extend(["--scope".into(), "user".into()]);
        }
        _ => return None,
    }
    args.push(name.to_owned());
    Some(Invocation {
        program,
        args,
        env,
        cwd: roots.home.clone(),
    })
}

/// Apply a disconnect plan: re-read the configuration, check that each entry is still
/// there and still Yardmaster's, run the vendor's `mcp remove`, then read again and
/// confirm it is gone. Steps that were not writes are reported as planned.
#[must_use]
pub fn apply_mcp_disconnect(plan: &McpRemovePlan) -> WriteReport {
    let before = inventory(&plan.roots, &[]);
    let mut results: Vec<Applied> = Vec::with_capacity(plan.steps.len());
    let mut written = Vec::new();
    for (index, ((step, run), entry)) in plan
        .steps
        .iter()
        .zip(&plan.runs)
        .zip(&plan.entries)
        .enumerate()
    {
        let (Some(run), Some(entry)) = (run.as_ref(), entry.as_ref()) else {
            results.push(step.carried());
            continue;
        };
        if step.kind != PlanKind::Write {
            results.push(step.carried());
            continue;
        }
        let still = user_level(&before, &step.agent).find(|s| s.name == entry.name);
        match still {
            None => {
                results.push(step.applied(Outcome::Skipped, "already gone"));
                continue;
            }
            Some(s) if !is_self_entry(s) || s.identity != entry.identity => {
                results.push(step.applied(
                    Outcome::Refused,
                    format!(
                        "{} changed since the dry run and no longer starts Yardmaster",
                        entry.name
                    ),
                ));
                continue;
            }
            Some(_) => {}
        }
        match run.run() {
            Ok(_) => {
                results.push(step.applied(Outcome::Failed, "not verified"));
                written.push(index);
            }
            Err(why) => results.push(step.applied(Outcome::Failed, why)),
        }
    }
    if !written.is_empty() {
        let after = inventory(&plan.roots, &[]);
        for index in written {
            let step = &plan.steps[index];
            let Some(entry) = plan.entries[index].as_ref() else {
                continue;
            };
            let left = user_level(&after, &step.agent).any(|s| s.name == entry.name);
            results[index] = if left {
                step.applied(
                    Outcome::Failed,
                    format!(
                        "the command succeeded, but {} still lists {}",
                        step.agent.label(),
                        entry.name
                    ),
                )
            } else {
                step.applied(
                    Outcome::Done,
                    format!("removed from {}", entry.source.display()),
                )
            };
        }
    }
    WriteReport { results }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn stdio(command: &str, args: &[&str]) -> Transport {
        Transport::Stdio {
            command: command.into(),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
        }
    }

    fn entry(name: &str, transport: Transport) -> McpServer {
        McpServer {
            agent: Agent::ClaudeCode,
            name: name.into(),
            scope: Scope::User,
            project: None,
            source: PathBuf::from("/h/.claude.json"),
            identity: transport.identity(),
            transport,
            enabled: true,
            env_keys: Vec::new(),
            has_secrets: false,
        }
    }

    #[test]
    fn recognises_every_install_of_yardmaster() {
        let yes = [
            stdio("yardmaster-mcp", &[]),
            stdio("/opt/homebrew/bin/yardmaster-mcp", &[]),
            stdio(r"C:\Users\me\.cargo\bin\yardmaster-mcp.exe", &[]),
            stdio(
                "/Applications/Yardmaster.app/Contents/MacOS/yardmaster-app",
                &["--mcp"],
            ),
            stdio(r"C:\Program Files\Yardmaster\Yardmaster.exe", &["--mcp"]),
            stdio("/home/me/Apps/Yardmaster_0.1.0_amd64.AppImage", &["--mcp"]),
        ];
        for t in yes {
            assert!(is_self_entry(&entry("x", t.clone())), "{t:?}");
        }
        let no = [
            stdio("yardmaster-mcp", &["--other"]),
            stdio("/usr/bin/yardmaster-app", &[]),
            stdio("/usr/bin/yardmaster", &["limits", "relay"]),
            stdio("npx", &["-y", "yardmaster-mcp"]),
            Transport::Http {
                url: "https://example.com/yardmaster-mcp".into(),
            },
        ];
        for t in no {
            assert!(!is_self_entry(&entry("yardmaster", t.clone())), "{t:?}");
        }
    }

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ym-connect-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn problem_refuses_paths_agents_cannot_keep() {
        assert!(SelfCommand::app(PathBuf::from("yardmaster-app"))
            .problem()
            .is_some());
        let home = temp_home("problem");
        let missing = home.join("nope");
        assert!(SelfCommand::app(missing).problem().is_some());
        let real = home.join("yardmaster-app");
        fs::write(&real, b"").unwrap();
        assert_eq!(SelfCommand::app(real.clone()).problem(), None);
        #[cfg(unix)]
        {
            let moved = SelfCommand::app(PathBuf::from(
                "/private/var/folders/x/AppTranslocation/ABC/d/Yardmaster.app/Contents/MacOS/yardmaster-app",
            ));
            // Not a file either way; the translocation check needs one that exists.
            assert!(moved.problem().is_some());
        }
        fs::remove_dir_all(home).unwrap();
    }

    /// A home with Claude Code (`.claude.json` holding `servers`) and Codex installed.
    fn home_with(tag: &str, servers: &str) -> (PathBuf, ConfigRoots) {
        let home = temp_home(tag);
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::create_dir_all(home.join(".codex")).unwrap();
        fs::write(
            home.join(".claude.json"),
            format!(r#"{{"mcpServers":{{{servers}}}}}"#),
        )
        .unwrap();
        let roots = ConfigRoots::under(&home);
        (home, roots)
    }

    #[allow(clippy::unnecessary_wraps)] // the signature `find` has to have
    fn fake_find(name: &str) -> Option<PathBuf> {
        Some(PathBuf::from(format!("/fake/bin/{name}")))
    }

    #[test]
    fn status_and_connect_plan() {
        let (home, roots) = home_with("plan", "");
        let program = home.join("yardmaster-app");
        fs::write(&program, b"").unwrap();
        let server = SelfCommand::app(program.clone());

        let status = status_with(&roots, &inventory(&roots, &[]), &fake_find);
        let agents: Vec<_> = status.iter().map(|c| c.agent.clone()).collect();
        assert_eq!(agents, vec![Agent::ClaudeCode, Agent::Codex]);
        assert!(status.iter().all(|c| c.state == SelfState::Missing));
        assert!(status.iter().all(|c| c.can_add && c.can_remove));

        let plan = connect_with(&roots, &server, &[], &fake_find).unwrap();
        assert_eq!(plan.writes(), 2);
        let claude = &plan.steps()[0];
        assert_eq!(claude.agent, Agent::ClaudeCode);
        assert!(
            claude.detail.contains("mcp add --scope user yardmaster --"),
            "{}",
            claude.detail
        );
        assert!(claude.detail.contains("--mcp"), "{}", claude.detail);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn connected_broken_and_taken() {
        let (home, roots) = home_with("states", "");
        let program = home.join("yardmaster-app");
        fs::write(&program, b"").unwrap();
        let shown = program.to_string_lossy().replace('\\', "\\\\");
        fs::write(
            home.join(".claude.json"),
            format!(
                r#"{{"mcpServers":{{"yardmaster":{{"command":"{shown}","args":["--mcp"]}}}}}}"#
            ),
        )
        .unwrap();
        fs::write(
            home.join(".codex").join("config.toml"),
            "[mcp_servers.yardmaster]\ncommand = \"npx\"\nargs = [\"-y\", \"other\"]\n",
        )
        .unwrap();
        let status = status_with(&roots, &inventory(&roots, &[]), &fake_find);
        assert_eq!(status[0].state, SelfState::Connected, "{status:?}");
        assert_eq!(status[1].state, SelfState::Taken, "{status:?}");

        // Connecting again skips Claude Code and refuses Codex's other server.
        let server = SelfCommand::app(program.clone());
        let plan = connect_with(
            &roots,
            &server,
            &[Agent::ClaudeCode, Agent::Codex],
            &fake_find,
        )
        .unwrap();
        assert_eq!(plan.steps()[0].kind, PlanKind::Skip, "{:?}", plan.steps());
        assert_eq!(plan.steps()[1].kind, PlanKind::Refuse, "{:?}", plan.steps());

        // Another install of Yardmaster is named as such, not as a stranger.
        let other = home.join("other-yardmaster-app");
        fs::write(&other, b"").unwrap();
        let plan = connect_with(
            &roots,
            &SelfCommand::app(other),
            &[Agent::ClaudeCode],
            &fake_find,
        )
        .unwrap();
        assert_eq!(plan.steps()[0].kind, PlanKind::Refuse);
        assert!(
            plan.steps()[0].detail.contains("disconnect it first"),
            "{}",
            plan.steps()[0].detail
        );

        // The binary goes away: broken.
        fs::remove_file(&program).unwrap();
        let status = status_with(&roots, &inventory(&roots, &[]), &fake_find);
        assert_eq!(status[0].state, SelfState::Broken);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn disconnect_removes_only_yardmaster() {
        let (home, roots) = home_with(
            "remove",
            r#""ym":{"command":"yardmaster-mcp"},"yardmaster2":{"command":"npx","args":["x"]}"#,
        );
        fs::write(
            home.join(".codex").join("config.toml"),
            "[mcp_servers.yardmaster]\ncommand = \"npx\"\nargs = [\"-y\", \"other\"]\n",
        )
        .unwrap();
        let plan = disconnect_with(&roots, &[], &fake_find);
        // Codex's `yardmaster` is somebody else's server: not a target.
        assert_eq!(plan.steps().len(), 1, "{:?}", plan.steps());
        let step = &plan.steps()[0];
        assert_eq!(step.agent, Agent::ClaudeCode);
        assert_eq!(step.item, "ym");
        assert_eq!(step.kind, PlanKind::Write);
        assert!(
            step.detail.ends_with("mcp remove --scope user ym"),
            "{}",
            step.detail
        );

        let plan = disconnect_with(&roots, &[Agent::Codex], &fake_find);
        assert_eq!(plan.steps()[0].kind, PlanKind::Skip);
        assert_eq!(plan.writes(), 0);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn agents_without_a_remove_command_are_refused_with_a_place() {
        let program = PathBuf::from("/fake/bin/x");
        let roots = ConfigRoots::under(Path::new("/h"));
        for agent in [Agent::OpenCode, Agent::Pi, Agent::Cursor] {
            assert!(remove_invocation(&agent, "yardmaster", &roots, program.clone()).is_none());
            assert!(manual_place(&agent).is_some());
        }
        let codex = remove_invocation(&Agent::Codex, "yardmaster", &roots, program).unwrap();
        assert_eq!(codex.args, vec!["mcp", "remove", "yardmaster"]);
    }

    #[test]
    fn disconnect_refuses_invalid_server_names() {
        let roots = ConfigRoots::under(Path::new("/h"));
        for bad in ["--scope", "-h", "has space", "../evil"] {
            let e = entry(bad, stdio("yardmaster-mcp", &[]));
            let (step, run) = remove_step(&Agent::ClaudeCode, &e, &roots, &fake_find);
            assert_eq!(step.kind, PlanKind::Refuse, "{bad}: {step:?}");
            assert!(run.is_none(), "{bad}");
        }
    }
}
