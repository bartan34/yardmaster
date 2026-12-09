//! Copy an MCP server to other agents, through each agent's own `mcp add` command.
//!
//! | Agent | Command (always user level) | Pointed at Yardmaster's view by |
//! |---|---|---|
//! | Claude Code | `claude mcp add --scope user [--transport http\|sse] <name> <url>`, or `… <name> -- <command> <args…>` | `CLAUDE_CONFIG_DIR` = the folder of the `.claude.json` that is read, removed when that is `~/.claude.json` |
//! | Codex | `codex mcp add <name> --url <url>`, or `… <name> -- <command> <args…>` | `CODEX_HOME` |
//! | OpenCode | `opencode mcp add --global <name> --url <url>`, or `… -- <command> <args…>` | `XDG_CONFIG_HOME` |
//! | Gemini CLI | `gemini mcp add --scope user --transport http\|sse <name> <url>`, or `… <name> <command> -- <args…>` | `GEMINI_CLI_HOME` = the folder holding `.gemini` |
//! | Qwen Code | `qwen mcp add --scope user --transport http\|sse <name> <url>`, or `… <name> <command> -- <args…>` | `QWEN_HOME` |
//! | Pi | `pi mcp add <name> --url <url>`, or `… <name> -- <command> <args…>` (streamable HTTP only) | `PI_CODING_AGENT_DIR` |
//! | Cursor, Kimi Code, Antigravity | refused: none has a command that adds a server | |
//!
//! `qwen mcp add` and `pi mcp add` replace a server of the same name without asking, so
//! a target that already has the name (for Pi, also a name that differs only in `-`
//! and `_`, which Pi treats as the same) is refused at the dry run and checked again
//! right before the command runs.
//!
//! Only what the inventory already shows is copied: the name and the command line or
//! URL. A server whose entry has environment variables, headers, or anything that
//! looks like a credential is refused (the values would otherwise sit on a command
//! line, visible to every process, and spread into another file); so is one that
//! starts a program by a relative path, which only works inside its own project.
//! Name and arguments are passed after `--` or as validated words, never through a
//! shell.

use std::path::{Path, PathBuf};

use serde::Serialize;
use yardmaster_core::redact::redact_text;
use yardmaster_core::Agent;

use super::cli::{self, Invocation};
use super::{is_dir, Applied, Outcome, PlanKind, Planned, WriteReport};
use crate::config::{inventory, ConfigRoots, Inventory, McpServer, Scope, Transport};
use crate::error::{Error, Result};

/// Longest server name accepted.
const MAX_NAME: usize = 64;

/// Which server to copy: its name, and the agent whose entry to copy from when
/// several agents use the name for different servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpPick {
    /// The server's name.
    pub name: String,
    /// The agent to copy from (any agent when `None`).
    pub agent: Option<Agent>,
}

/// The dry run of copying one server. Built only by [`plan_mcp_copy`]; applied only
/// by [`apply_mcp_copy`].
#[derive(Debug, Clone, Serialize)]
pub struct McpCopyPlan {
    source: McpServer,
    steps: Vec<Planned>,
    #[serde(skip)]
    runs: Vec<Option<Invocation>>,
    #[serde(skip)]
    roots: ConfigRoots,
    #[serde(skip)]
    hints: Vec<PathBuf>,
    /// The source is Yardmaster's own server ([`super::connect`]), built rather than
    /// read from an agent's file, so there is no entry to re-check before applying.
    #[serde(skip)]
    own: bool,
}

impl McpCopyPlan {
    /// The entry that is copied.
    #[must_use]
    pub fn source(&self) -> &McpServer {
        &self.source
    }

    /// One step per target agent, in the order asked for.
    #[must_use]
    pub fn steps(&self) -> &[Planned] {
        &self.steps
    }

    /// How many steps write something.
    #[must_use]
    pub fn writes(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| s.kind == PlanKind::Write)
            .count()
    }

    /// Replace the steps `change` returns a new step for; a replaced step runs nothing.
    pub(super) fn retarget(&mut self, change: impl Fn(&Planned) -> Option<Planned>) {
        for (step, run) in self.steps.iter_mut().zip(self.runs.iter_mut()) {
            if let Some(new) = change(step) {
                *step = new;
                *run = None;
            }
        }
    }
}

/// Plan copying the server `pick` names to the agents in `to` (every installed agent
/// when empty, except the one that already has it at user level). `hints` are extra
/// project folders to read (see [`inventory`]). Reads files and looks up the vendor
/// CLIs; writes nothing.
///
/// # Errors
///
/// [`Error::NoServer`] when no agent has a server by that name;
/// [`Error::AmbiguousServer`] when the name stands for different servers and `pick`
/// does not say which agent's to copy.
pub fn plan_mcp_copy(
    roots: &ConfigRoots,
    hints: &[PathBuf],
    pick: &McpPick,
    to: &[Agent],
) -> Result<McpCopyPlan> {
    plan_with(roots, hints, pick, to, &|name| cli::find(name, &roots.home))
}

fn plan_with(
    roots: &ConfigRoots,
    hints: &[PathBuf],
    pick: &McpPick,
    to: &[Agent],
    find: &dyn Fn(&str) -> Option<PathBuf>,
) -> Result<McpCopyPlan> {
    let inv = inventory(roots, hints);
    let source = pick_source(&inv, pick)?.clone();
    let targets = if to.is_empty() {
        default_targets(roots, &inv, &source)
    } else {
        dedup(to)
    };
    Ok(plan_for(roots, hints, &inv, source, &targets, find, false))
}

/// `to` without repeats, in order.
pub(super) fn dedup(to: &[Agent]) -> Vec<Agent> {
    let mut seen: Vec<Agent> = Vec::new();
    for agent in to {
        if !seen.contains(agent) {
            seen.push(agent.clone());
        }
    }
    seen
}

/// The plan for copying `source` to `targets`, given the inventory it was planned on.
pub(super) fn plan_for(
    roots: &ConfigRoots,
    hints: &[PathBuf],
    inv: &Inventory,
    source: McpServer,
    targets: &[Agent],
    find: &dyn Fn(&str) -> Option<PathBuf>,
    own: bool,
) -> McpCopyPlan {
    let problem = source_problem(&source);
    let (steps, runs) = targets
        .iter()
        .map(|agent| plan_step(agent, &source, problem.as_deref(), inv, roots, find))
        .unzip();
    let mut hints = hints.to_vec();
    hints.extend(source.project.clone());
    McpCopyPlan {
        source,
        steps,
        runs,
        roots: roots.clone(),
        hints,
        own,
    }
}

/// Apply a plan: re-read the configuration, check that the copied entry and each
/// target are as planned, run each command, then read the files again and confirm the
/// server is listed. Steps that were not writes are reported as they were planned.
#[must_use]
pub fn apply_mcp_copy(plan: &McpCopyPlan) -> WriteReport {
    let before = inventory(&plan.roots, &plan.hints);
    let source_ok = plan.own || before.mcp.iter().any(|s| same_entry(s, &plan.source));
    let name = &plan.source.name;
    let mut results: Vec<Applied> = Vec::with_capacity(plan.steps.len());
    let mut written = Vec::new();
    for (index, (step, run)) in plan.steps.iter().zip(&plan.runs).enumerate() {
        let Some(run) = run.as_ref().filter(|_| step.kind == PlanKind::Write) else {
            results.push(step.carried());
            continue;
        };
        if !source_ok {
            results.push(step.applied(
                Outcome::Refused,
                "the entry changed since the dry run; plan again",
            ));
            continue;
        }
        if let Some(existing) =
            user_level(&before, &step.agent).find(|s| same_name(&step.agent, &s.name, name))
        {
            results.push(
                if !plan.source.identity.is_empty() && existing.identity == plan.source.identity {
                    step.applied(
                        Outcome::Skipped,
                        if existing.name == *name {
                            "already there".to_owned()
                        } else {
                            format!("already there as {}", existing.name)
                        },
                    )
                } else {
                    step.applied(
                        Outcome::Refused,
                        format!("a different server named {name} appeared since the dry run"),
                    )
                },
            );
            continue;
        }
        if let Some(existing) = user_level(&before, &step.agent)
            .find(|s| !plan.source.identity.is_empty() && s.identity == plan.source.identity)
        {
            results.push(step.applied(
                Outcome::Skipped,
                format!("already there as {}", existing.name),
            ));
            continue;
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
        let after = inventory(&plan.roots, &plan.hints);
        for index in written {
            let step = &plan.steps[index];
            let found = user_level(&after, &step.agent)
                .find(|s| &s.name == name && s.identity == plan.source.identity);
            results[index] = match found {
                Some(server) => step.applied(
                    Outcome::Done,
                    format!("added to {}", server.source.display()),
                ),
                None => step.applied(
                    Outcome::Failed,
                    format!(
                        "the command succeeded, but {}'s user configuration does not list {name}",
                        step.agent.label()
                    ),
                ),
            };
        }
    }
    WriteReport { results }
}

/// The entry `pick` names. Several agents may have it; they must agree on what it is
/// unless `pick` names the agent. A user-level, enabled entry is preferred.
fn pick_source<'a>(inv: &'a Inventory, pick: &McpPick) -> Result<&'a McpServer> {
    let candidates: Vec<&McpServer> = inv
        .mcp
        .iter()
        .filter(|s| s.name == pick.name && pick.agent.as_ref().is_none_or(|a| &s.agent == a))
        .collect();
    let Some(first) = candidates.first() else {
        return Err(Error::NoServer {
            name: pick.name.clone(),
            agent: pick.agent.as_ref().map(Agent::label),
        });
    };
    let same = candidates
        .iter()
        .all(|s| !s.identity.is_empty() && s.identity == first.identity);
    if !same {
        return Err(Error::AmbiguousServer {
            name: pick.name.clone(),
            choices: candidates
                .iter()
                .map(|s| {
                    let place = s
                        .project
                        .as_ref()
                        .map_or_else(String::new, |p| format!(" in {}", p.display()));
                    format!("{} ({}{place})", s.agent.label(), s.scope.label())
                })
                .collect(),
        });
    }
    Ok(candidates
        .iter()
        .min_by_key(|s| (s.scope != Scope::User, !s.enabled, !inv.in_written_file(s)))
        .copied()
        .unwrap_or(first))
}

/// Every agent installed here that can hold a server, minus the one whose user-level
/// entry is the source (an entry in the second Claude Code state file does not count:
/// Claude Code is then still a target, written to `~/.claude.json`).
fn default_targets(roots: &ConfigRoots, inv: &Inventory, source: &McpServer) -> Vec<Agent> {
    MCP_AGENTS
        .into_iter()
        .filter(|a| installed(a, roots))
        .filter(|a| {
            !(source.scope == Scope::User && &source.agent == a && inv.in_written_file(source))
        })
        .collect()
}

/// Every agent that holds MCP servers, in the order plans list them.
pub(super) const MCP_AGENTS: [Agent; 9] = [
    Agent::ClaudeCode,
    Agent::Codex,
    Agent::OpenCode,
    Agent::Cursor,
    Agent::GeminiCli,
    Agent::QwenCode,
    Agent::Pi,
    Agent::KimiCode,
    Agent::Antigravity,
];

pub(super) fn installed(agent: &Agent, roots: &ConfigRoots) -> bool {
    match agent {
        Agent::ClaudeCode => {
            is_dir(roots.claude.as_deref())
                || roots.claude_json.as_deref().is_some_and(Path::is_file)
        }
        Agent::Codex => is_dir(roots.codex.as_deref()),
        Agent::OpenCode => is_dir(roots.opencode.as_deref()),
        Agent::Cursor => is_dir(roots.cursor.as_deref()),
        Agent::GeminiCli => is_dir(roots.gemini.as_deref()),
        Agent::QwenCode => is_dir(roots.qwen.as_deref()),
        Agent::Pi => is_dir(roots.pi.as_deref()),
        Agent::KimiCode => is_dir(roots.kimi.as_deref()),
        Agent::Antigravity => is_dir(roots.antigravity.as_deref()),
        _ => false,
    }
}

/// Whether `agent` takes `a` and `b` for the same server name: Pi treats names that
/// differ only in `-` and `_` as one; every other agent compares them exactly.
pub(super) fn same_name(agent: &Agent, a: &str, b: &str) -> bool {
    if *agent == Agent::Pi {
        a.len() == b.len()
            && a.bytes()
                .zip(b.bytes())
                .all(|(x, y)| x == y || matches!((x, y), (b'-', b'_') | (b'_', b'-')))
    } else {
        a == b
    }
}

/// `agent`'s user-level servers in the file its command writes; what a second Claude
/// Code state file holds neither blocks a copy nor confirms one.
pub(super) fn user_level<'a>(
    inv: &'a Inventory,
    agent: &'a Agent,
) -> impl Iterator<Item = &'a McpServer> {
    inv.mcp
        .iter()
        .filter(move |s| &s.agent == agent && s.scope == Scope::User && inv.in_written_file(s))
}

fn plan_step(
    agent: &Agent,
    source: &McpServer,
    problem: Option<&str>,
    inv: &Inventory,
    roots: &ConfigRoots,
    find: &dyn Fn(&str) -> Option<PathBuf>,
) -> (Planned, Option<Invocation>) {
    let name = source.name.as_str();
    let refuse = |why: String| (Planned::new(agent, name, PlanKind::Refuse, why), None);
    let skip = |why: String| (Planned::new(agent, name, PlanKind::Skip, why), None);
    let binary = match agent {
        Agent::ClaudeCode => Some("claude"),
        Agent::Codex => Some("codex"),
        Agent::OpenCode => Some("opencode"),
        Agent::GeminiCli => Some("gemini"),
        Agent::QwenCode => Some("qwen"),
        Agent::Pi => Some("pi"),
        Agent::Cursor | Agent::KimiCode | Agent::Antigravity => None,
        other => return refuse(format!("{} cannot be configured here", other.label())),
    };
    if !installed(agent, roots) {
        return refuse(format!("{} is not installed here", agent.label()));
    }
    if let Some(same) = user_level(inv, agent).find(|s| same_name(agent, &s.name, name)) {
        return if !source.identity.is_empty() && same.identity == source.identity {
            skip(if same.name == name {
                "already there".to_owned()
            } else {
                format!("already there as {}", same.name)
            })
        } else {
            refuse(format!(
                "{} already has a different server named {name}",
                agent.label()
            ))
        };
    }
    if let Some(same) = user_level(inv, agent)
        .find(|s| !source.identity.is_empty() && s.identity == source.identity)
    {
        return skip(format!("already there as {}", same.name));
    }
    let Some(binary) = binary else {
        let place = match agent {
            Agent::Cursor => "in Cursor Settings, MCP",
            Agent::KimiCode => "to Kimi Code's mcp.json by hand",
            _ => "in Antigravity's MCP settings",
        };
        return refuse(format!(
            "{} has no command that adds a server; add it {place}",
            agent.label()
        ));
    };
    if let Some(problem) = problem {
        return refuse(problem.to_owned());
    }
    if matches!(agent, Agent::Codex | Agent::Pi)
        && matches!(source.transport, Transport::Sse { .. })
    {
        return refuse(format!(
            "{} reaches remote servers over streamable HTTP only, and this one uses SSE",
            agent.label()
        ));
    }
    if matches!(agent, Agent::GeminiCli | Agent::QwenCode) {
        if let Transport::Stdio { command, .. } = &source.transport {
            // `gemini mcp add` and `qwen mcp add` take the command before `--`, where a
            // leading `-` would read as an option.
            if command.starts_with('-') {
                return refuse(format!(
                    "{} would read the command {command} as an option",
                    agent.label()
                ));
            }
        }
    }
    let Some(program) = find(binary) else {
        return refuse(format!(
            "`{binary}` was not found on PATH or in the usual install folders"
        ));
    };
    match invocation(agent, source, roots, program) {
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

/// The command that adds `source` to `agent` at user level, with the environment that
/// makes it write the file Yardmaster reads.
fn invocation(
    agent: &Agent,
    source: &McpServer,
    roots: &ConfigRoots,
    program: PathBuf,
) -> Option<Invocation> {
    let name = source.name.clone();
    let mut args: Vec<String> = vec!["mcp".into(), "add".into()];
    let mut env: Vec<(String, Option<PathBuf>)> = Vec::new();
    let command_line = |command: &String, rest: &Vec<String>| {
        let mut words = vec!["--".to_owned(), command.clone()];
        words.extend(rest.iter().cloned());
        words
    };
    match agent {
        Agent::ClaudeCode => {
            env.push(claude_env(roots)?);
            args.extend(["--scope".into(), "user".into()]);
            match &source.transport {
                Transport::Http { url } => {
                    args.extend(["--transport".into(), "http".into(), name, url.clone()]);
                }
                Transport::Sse { url } => {
                    args.extend(["--transport".into(), "sse".into(), name, url.clone()]);
                }
                Transport::Stdio {
                    command,
                    args: rest,
                } => {
                    args.push(name);
                    args.extend(command_line(command, rest));
                }
                Transport::Unknown => return None,
            }
        }
        Agent::Codex => {
            env.push(("CODEX_HOME".into(), Some(roots.codex.clone()?)));
            args.push(name);
            match &source.transport {
                Transport::Http { url } => args.extend(["--url".into(), url.clone()]),
                Transport::Stdio {
                    command,
                    args: rest,
                } => {
                    args.extend(command_line(command, rest));
                }
                Transport::Sse { .. } | Transport::Unknown => return None,
            }
        }
        Agent::OpenCode => {
            let dir = roots.opencode.as_ref()?;
            if dir.file_name()? != "opencode" {
                return None;
            }
            env.push(("XDG_CONFIG_HOME".into(), Some(dir.parent()?.to_path_buf())));
            args.extend(["--global".into(), name]);
            match &source.transport {
                Transport::Http { url } | Transport::Sse { url } => {
                    args.extend(["--url".into(), url.clone()]);
                }
                Transport::Stdio {
                    command,
                    args: rest,
                } => {
                    args.extend(command_line(command, rest));
                }
                Transport::Unknown => return None,
            }
        }
        Agent::GeminiCli => {
            let (home, words) = gemini_args(source, roots)?;
            env.push(("GEMINI_CLI_HOME".into(), Some(home)));
            args.extend(words);
        }
        Agent::QwenCode => {
            // `QWEN_HOME` is the folder itself; a relative one would resolve against
            // the child's working folder, not the one Yardmaster read.
            let dir = roots.qwen.as_ref().filter(|d| d.is_absolute())?;
            env.push(("QWEN_HOME".into(), Some(dir.clone())));
            args.extend(gemini_words(source)?);
        }
        Agent::Pi => {
            let dir = roots.pi.as_ref().filter(|d| d.is_absolute())?;
            env.push(("PI_CODING_AGENT_DIR".into(), Some(dir.clone())));
            args.extend(pi_words(source)?);
        }
        _ => return None,
    }
    Some(Invocation {
        program,
        args,
        env,
        cwd: roots.home.clone(),
    })
}

/// `CLAUDE_CONFIG_DIR` for a `claude` command that must write the `.claude.json`
/// Yardmaster reads: removed when that is `~/.claude.json` (the default), else the
/// file's folder.
pub(super) fn claude_env(roots: &ConfigRoots) -> Option<(String, Option<PathBuf>)> {
    let json = roots.claude_json.as_ref()?;
    let dir = if *json == roots.home.join(".claude.json") {
        None
    } else {
        Some(json.parent()?.to_path_buf())
    };
    Some(("CLAUDE_CONFIG_DIR".into(), dir))
}

/// `GEMINI_CLI_HOME` for the `.gemini` folder Yardmaster reads (it stands in for the
/// home folder, so the folder must be named `.gemini`).
pub(super) fn gemini_home(roots: &ConfigRoots) -> Option<PathBuf> {
    let dir = roots.gemini.as_ref()?;
    if dir.file_name()? != ".gemini" {
        return None;
    }
    Some(dir.parent()?.to_path_buf())
}

/// The words after `pi mcp add` for `source`. User level is Pi's default (`--local`
/// would write the project's file); remote servers are streamable HTTP only.
fn pi_words(source: &McpServer) -> Option<Vec<String>> {
    let mut words = vec![source.name.clone()];
    match &source.transport {
        Transport::Http { url } => words.extend(["--url".into(), url.clone()]),
        Transport::Stdio { command, args } => {
            words.extend(["--".to_owned(), command.clone()]);
            words.extend(args.iter().cloned());
        }
        Transport::Sse { .. } | Transport::Unknown => return None,
    }
    Some(words)
}

/// `GEMINI_CLI_HOME` and the words after `gemini mcp add` for `source`.
/// `GEMINI_CLI_HOME` stands in for the home folder (`.gemini` is appended), so the
/// folder Yardmaster reads must be named `.gemini`.
fn gemini_args(source: &McpServer, roots: &ConfigRoots) -> Option<(PathBuf, Vec<String>)> {
    Some((gemini_home(roots)?, gemini_words(source)?))
}

/// The words after `mcp add` for Gemini CLI and Qwen Code (a Gemini CLI fork with the
/// same command).
fn gemini_words(source: &McpServer) -> Option<Vec<String>> {
    let name = source.name.clone();
    // Without `--scope user` the server goes to the project in the working folder.
    let mut words: Vec<String> = vec!["--scope".into(), "user".into()];
    match &source.transport {
        Transport::Http { url } => {
            words.extend(["--transport".into(), "http".into(), name, url.clone()]);
        }
        Transport::Sse { url } => {
            words.extend(["--transport".into(), "sse".into(), name, url.clone()]);
        }
        Transport::Stdio { command, args } => {
            if command.starts_with('-') {
                return None;
            }
            // Name and command are positionals; the arguments go after `--` so none is
            // read as an option of `gemini mcp add`.
            words.extend([name, command.clone(), "--".into()]);
            words.extend(args.iter().cloned());
        }
        Transport::Unknown => return None,
    }
    Some(words)
}

/// Why this entry cannot be copied by Yardmaster, if it cannot.
fn source_problem(source: &McpServer) -> Option<String> {
    let name = &source.name;
    if !valid_name(name) {
        return Some(format!(
            "the name {name:?} is not 1 to {MAX_NAME} letters, digits, '-' and '_' (not starting with '-'), which every agent accepts"
        ));
    }
    if !source.env_keys.is_empty() {
        return Some(format!(
            "it passes environment variables or headers ({}); add it by hand so their values never go through Yardmaster",
            source.env_keys.join(", ")
        ));
    }
    if source.has_secrets {
        return Some("its entry holds a credential; add it by hand".to_owned());
    }
    match &source.transport {
        Transport::Unknown => Some("its command or URL could not be read".to_owned()),
        Transport::Stdio { command, args } => {
            let words = || std::iter::once(command).chain(args);
            if command.trim().is_empty() {
                return Some("its command could not be read".to_owned());
            }
            if words().any(|w| w.chars().any(char::is_control)) {
                return Some("its command line has control characters".to_owned());
            }
            if is_relative_path(command) {
                return Some(format!(
                    "it starts {command} by a relative path, which works only inside its project"
                ));
            }
            if let Some(arg) = args.iter().find(|a| is_relative_arg(a)) {
                return Some(format!(
                    "its argument {arg} is a relative path, which works only inside its project"
                ));
            }
            let line = source.transport.label();
            if redact_text(&line) != line {
                return Some(
                    "its command line holds what looks like a credential; add it by hand"
                        .to_owned(),
                );
            }
            None
        }
        Transport::Http { url } | Transport::Sse { url } => {
            let lower = url.to_ascii_lowercase();
            let web = lower.starts_with("https://") || lower.starts_with("http://");
            if !web || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Some(format!("its URL {url} is not an http(s) address"));
            }
            if redact_text(url) != *url {
                return Some(
                    "its URL holds what looks like a credential; add it by hand".to_owned(),
                );
            }
            None
        }
    }
}

/// 1 to [`MAX_NAME`] ASCII letters, digits, `-`, `_`, not starting with `-` (Codex's
/// rule, and safe as a command-line word for the others).
pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A program named by a path that is not absolute (`./bin/server`, `bin\server.exe`,
/// `~/x`); a bare name (`npx`) is looked up on `PATH` and is fine.
fn is_relative_path(command: &str) -> bool {
    (command.contains('/') || command.contains('\\')) && !Path::new(command).is_absolute()
}

fn is_relative_arg(arg: &str) -> bool {
    ["./", "../", ".\\", "..\\"]
        .iter()
        .any(|p| arg.starts_with(p))
        || arg == "."
        || arg == ".."
}

/// The same entry as when the plan was made: same place and same content.
fn same_entry(a: &McpServer, b: &McpServer) -> bool {
    a.agent == b.agent
        && a.name == b.name
        && a.scope == b.scope
        && a.project == b.project
        && a.source == b.source
        && a.transport == b.transport
        && a.env_keys == b.env_keys
        && a.has_secrets == b.has_secrets
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn server(agent: Agent, name: &str, transport: Transport) -> McpServer {
        McpServer {
            agent,
            name: name.into(),
            scope: Scope::User,
            project: None,
            source: PathBuf::from("/x"),
            identity: transport.identity(),
            transport,
            enabled: true,
            env_keys: Vec::new(),
            has_secrets: false,
        }
    }

    fn stdio(command: &str, args: &[&str]) -> Transport {
        Transport::Stdio {
            command: command.into(),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
        }
    }

    fn http(url: &str) -> Transport {
        Transport::Http { url: url.into() }
    }

    #[test]
    fn names_are_checked() {
        for good in ["figma", "node_repl", "Atlassian", "a-1", "_x"] {
            assert!(valid_name(good), "{good}");
        }
        for bad in ["", "-x", "has space", "dots.too", "ü", &"x".repeat(65)] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn problems_name_the_reason() {
        let ok = server(
            Agent::Codex,
            "pw",
            stdio("npx", &["-y", "@playwright/mcp@latest"]),
        );
        assert_eq!(source_problem(&ok), None);
        assert_eq!(
            source_problem(&server(
                Agent::Codex,
                "w",
                http("https://mcp.figma.com/mcp")
            )),
            None
        );

        let mut env = ok.clone();
        env.env_keys = vec!["API_KEY".into()];
        assert!(source_problem(&env).unwrap().contains("API_KEY"));
        let mut secret = ok.clone();
        secret.has_secrets = true;
        assert!(source_problem(&secret).unwrap().contains("credential"));

        let cases = [
            (stdio("./bin/server", &[]), "relative path"),
            (stdio("node", &["../server.js"]), "relative path"),
            (stdio("npx", &["x", "--api-key", "abc123"]), "credential"),
            (
                stdio("npx", &["ghp_abcdefghijklmnopqrstuvwxyz0123456789"]),
                "credential",
            ),
            (stdio("npx", &["a\nb"]), "control characters"),
            (stdio(" ", &[]), "could not be read"),
            (http("file:///etc/passwd"), "not an http(s) address"),
            (
                http("https://x.example/mcp?api_key=abcdef123456"),
                "credential",
            ),
            (http("https://user:pass@x.example/mcp"), "credential"),
            (Transport::Unknown, "could not be read"),
        ];
        for (transport, expect) in cases {
            let problem = source_problem(&server(Agent::Codex, "s", transport.clone()));
            assert!(
                problem.as_deref().is_some_and(|p| p.contains(expect)),
                "{transport:?}: {problem:?}"
            );
        }
        assert!(
            source_problem(&server(Agent::Codex, "-s", http("https://x.example")))
                .unwrap()
                .contains("name")
        );
    }

    #[test]
    fn invocations_per_agent_and_transport() {
        let home = PathBuf::from("/h");
        let mut roots = ConfigRoots::under(&home);
        let pw = server(Agent::Codex, "pw", stdio("npx", &["-y", "@playwright/mcp"]));
        let figma = server(Agent::Codex, "figma", http("https://mcp.figma.com/mcp"));
        let old = server(
            Agent::Codex,
            "old",
            Transport::Sse {
                url: "https://o.example/sse".into(),
            },
        );
        let prog = PathBuf::from("/bin/tool");
        let args = |agent: &Agent, s: &McpServer, roots: &ConfigRoots| {
            invocation(agent, s, roots, prog.clone()).map(|i| (i.args.join(" "), i.env))
        };

        let (a, env) = args(&Agent::ClaudeCode, &pw, &roots).unwrap();
        assert_eq!(a, "mcp add --scope user pw -- npx -y @playwright/mcp");
        assert_eq!(env, vec![("CLAUDE_CONFIG_DIR".to_owned(), None)]);
        let (a, _) = args(&Agent::ClaudeCode, &figma, &roots).unwrap();
        assert_eq!(
            a,
            "mcp add --scope user --transport http figma https://mcp.figma.com/mcp"
        );
        let (a, _) = args(&Agent::ClaudeCode, &old, &roots).unwrap();
        assert_eq!(
            a,
            "mcp add --scope user --transport sse old https://o.example/sse"
        );

        let (a, env) = args(&Agent::Codex, &pw, &roots).unwrap();
        assert_eq!(a, "mcp add pw -- npx -y @playwright/mcp");
        assert_eq!(
            env,
            vec![("CODEX_HOME".to_owned(), Some(home.join(".codex")))]
        );
        let (a, _) = args(&Agent::Codex, &figma, &roots).unwrap();
        assert_eq!(a, "mcp add figma --url https://mcp.figma.com/mcp");
        assert!(args(&Agent::Codex, &old, &roots).is_none());

        let (a, env) = args(&Agent::OpenCode, &pw, &roots).unwrap();
        assert_eq!(a, "mcp add --global pw -- npx -y @playwright/mcp");
        assert_eq!(
            env,
            vec![("XDG_CONFIG_HOME".to_owned(), Some(home.join(".config")))]
        );
        let (a, _) = args(&Agent::OpenCode, &old, &roots).unwrap();
        assert_eq!(a, "mcp add --global old --url https://o.example/sse");

        // A Claude folder from CLAUDE_CONFIG_DIR is passed on, so the write lands in
        // the file Yardmaster reads.
        roots.claude_json = Some(home.join(".claude").join(".claude.json"));
        let (_, env) = args(&Agent::ClaudeCode, &pw, &roots).unwrap();
        assert_eq!(
            env,
            vec![("CLAUDE_CONFIG_DIR".to_owned(), Some(home.join(".claude")))]
        );
        assert!(args(&Agent::Cursor, &pw, &roots).is_none());

        let (a, env) = args(&Agent::GeminiCli, &pw, &roots).unwrap();
        assert_eq!(
            a, "mcp add --scope user pw npx -- -y @playwright/mcp",
            "arguments after `--`, never read as options"
        );
        assert_eq!(
            env,
            vec![("GEMINI_CLI_HOME".to_owned(), Some(home.clone()))]
        );
        let (a, _) = args(&Agent::GeminiCli, &figma, &roots).unwrap();
        assert_eq!(
            a,
            "mcp add --scope user --transport http figma https://mcp.figma.com/mcp"
        );
        let (a, _) = args(&Agent::GeminiCli, &old, &roots).unwrap();
        assert_eq!(
            a,
            "mcp add --scope user --transport sse old https://o.example/sse"
        );
        let dashed = server(Agent::Codex, "d", stdio("-x", &[]));
        assert!(args(&Agent::GeminiCli, &dashed, &roots).is_none());
        // A Gemini folder not named `.gemini` cannot be reached through
        // GEMINI_CLI_HOME.
        roots.gemini = Some(home.join("gemini-data"));
        assert!(args(&Agent::GeminiCli, &pw, &roots).is_none());
    }

    #[test]
    fn qwen_and_pi_invocations() {
        // Qwen Code and Pi need an absolute folder, and `/h` is not one on Windows.
        let home = if cfg!(windows) {
            PathBuf::from(r"C:\h")
        } else {
            PathBuf::from("/h")
        };
        let mut roots = ConfigRoots::under(&home);
        let pw = server(Agent::Codex, "pw", stdio("npx", &["-y", "@playwright/mcp"]));
        let figma = server(Agent::Codex, "figma", http("https://mcp.figma.com/mcp"));
        let old = server(
            Agent::Codex,
            "old",
            Transport::Sse {
                url: "https://o.example/sse".into(),
            },
        );
        let dashed = server(Agent::Codex, "d", stdio("-x", &[]));
        let prog = PathBuf::from("/bin/tool");
        let args = |agent: &Agent, s: &McpServer, roots: &ConfigRoots| {
            invocation(agent, s, roots, prog.clone()).map(|i| (i.args.join(" "), i.env))
        };

        let (a, env) = args(&Agent::QwenCode, &pw, &roots).unwrap();
        assert_eq!(a, "mcp add --scope user pw npx -- -y @playwright/mcp");
        assert_eq!(
            env,
            vec![("QWEN_HOME".to_owned(), Some(home.join(".qwen")))]
        );
        let (a, _) = args(&Agent::QwenCode, &old, &roots).unwrap();
        assert_eq!(
            a,
            "mcp add --scope user --transport sse old https://o.example/sse"
        );
        assert!(args(&Agent::QwenCode, &dashed, &roots).is_none());

        let (a, env) = args(&Agent::Pi, &pw, &roots).unwrap();
        assert_eq!(a, "mcp add pw -- npx -y @playwright/mcp");
        assert_eq!(
            env,
            vec![(
                "PI_CODING_AGENT_DIR".to_owned(),
                Some(home.join(".pi").join("agent"))
            )]
        );
        let (a, _) = args(&Agent::Pi, &figma, &roots).unwrap();
        assert_eq!(a, "mcp add figma --url https://mcp.figma.com/mcp");
        assert!(args(&Agent::Pi, &old, &roots).is_none(), "Pi has no SSE");

        // A relative folder from QWEN_HOME or PI_CODING_AGENT_DIR would resolve
        // against the child's working folder.
        roots.qwen = Some(PathBuf::from("rel/.qwen"));
        roots.pi = Some(PathBuf::from("rel/agent"));
        assert!(args(&Agent::QwenCode, &pw, &roots).is_none());
        assert!(args(&Agent::Pi, &pw, &roots).is_none());
        assert!(args(&Agent::KimiCode, &pw, &roots).is_none());
        assert!(args(&Agent::Antigravity, &pw, &roots).is_none());
    }

    #[test]
    fn pi_names_that_differ_in_dash_and_underscore_are_one() {
        assert!(same_name(&Agent::Pi, "my-docs", "my_docs"));
        assert!(same_name(&Agent::Pi, "docs", "docs"));
        assert!(!same_name(&Agent::Pi, "docs", "docs2"));
        assert!(!same_name(&Agent::Pi, "my-docs", "my.docs"));
        assert!(!same_name(&Agent::Codex, "my-docs", "my_docs"));
    }

    #[test]
    fn agents_without_an_add_command_are_refused() {
        let (home, roots) = home_with_servers("refused");
        fs::create_dir_all(home.join(".kimi-code")).unwrap();
        fs::create_dir_all(home.join(".gemini").join("antigravity")).unwrap();
        let fake = |name: &str| Some(PathBuf::from(format!("/fake/{name}")));
        let plan = plan_with(&roots, &[], &pick("docs"), &[], &fake).unwrap();
        for agent in [Agent::KimiCode, Agent::Antigravity] {
            let step = plan
                .steps()
                .iter()
                .find(|s| s.agent == agent)
                .expect("installed, so a target");
            assert_eq!(step.kind, PlanKind::Refuse, "{agent:?}");
            assert!(step.detail.contains("no command that adds a server"));
        }
        assert!(plan
            .runs
            .iter()
            .zip(plan.steps())
            .all(|(run, step)| { run.is_some() == (step.kind == PlanKind::Write) }));
        let _ = fs::remove_dir_all(&home);
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "yardmaster-write-mcp-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A home with Cursor (holding the source servers), Codex, and Claude Code.
    fn home_with_servers(name: &str) -> (PathBuf, ConfigRoots) {
        let home = temp(name);
        fs::create_dir_all(home.join(".cursor")).unwrap();
        fs::create_dir_all(home.join(".codex")).unwrap();
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::write(
            home.join(".cursor").join("mcp.json"),
            r#"{ "mcpServers": {
                "docs": { "url": "https://docs.example.com/mcp" },
                "keyed": { "command": "npx", "args": ["keyed-mcp"], "env": { "API_KEY": "fake-value" } },
                "pw": { "command": "npx", "args": ["-y", "@playwright/mcp"] }
            } }"#,
        )
        .unwrap();
        fs::write(
            home.join(".codex").join("config.toml"),
            "[mcp_servers.playwright]\ncommand = \"npx\"\nargs = [\"-y\", \"@playwright/mcp\"]\n",
        )
        .unwrap();
        let roots = ConfigRoots::under(&home);
        (home, roots)
    }

    fn pick(name: &str) -> McpPick {
        McpPick {
            name: name.into(),
            agent: None,
        }
    }

    #[test]
    fn plans_skip_refuse_and_write() {
        let (home, roots) = home_with_servers("plan");
        let none = |_: &str| -> Option<PathBuf> { None };
        let fake = |name: &str| Some(PathBuf::from(format!("/fake/{name}")));

        let plan = plan_with(&roots, &[], &pick("pw"), &[], &fake).unwrap();
        let kinds: Vec<(String, PlanKind)> = plan
            .steps()
            .iter()
            .map(|s| (s.agent.label(), s.kind))
            .collect();
        // Cursor holds it at user level, so it is not a default target; OpenCode and
        // Gemini CLI are not installed in this home.
        assert_eq!(
            kinds,
            vec![
                ("Claude Code".to_owned(), PlanKind::Write),
                ("Codex".to_owned(), PlanKind::Skip),
            ]
        );
        assert_eq!(plan.steps()[1].detail, "already there as playwright");
        assert!(plan.steps()[0]
            .detail
            .ends_with("/fake/claude mcp add --scope user pw -- npx -y @playwright/mcp"));
        assert_eq!(plan.writes(), 1);

        let plan = plan_with(
            &roots,
            &[],
            &pick("docs"),
            &[
                Agent::Codex,
                Agent::Cursor,
                Agent::OpenCode,
                Agent::GeminiCli,
                Agent::Codex,
            ],
            &none,
        )
        .unwrap();
        let details: Vec<&str> = plan.steps().iter().map(|s| s.detail.as_str()).collect();
        assert_eq!(plan.steps().len(), 4, "duplicates are dropped");
        assert!(details[0].contains("`codex` was not found"));
        assert_eq!(
            plan.steps()[1].kind,
            PlanKind::Skip,
            "Cursor already has it"
        );
        assert!(details[2].contains("OpenCode is not installed"));
        assert!(details[3].contains("Gemini CLI is not installed"));

        let plan = plan_with(&roots, &[], &pick("keyed"), &[Agent::Codex], &fake).unwrap();
        assert_eq!(plan.steps()[0].kind, PlanKind::Refuse);
        assert!(plan.steps()[0].detail.contains("API_KEY"));
        let json = serde_json::to_string(&plan).unwrap();
        assert!(!json.contains("fake-value"), "values never reach a plan");

        assert!(matches!(
            plan_with(&roots, &[], &pick("absent"), &[], &fake),
            Err(Error::NoServer { .. })
        ));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn the_second_claude_file_is_read_but_never_written() {
        let (home, mut roots) = home_with_servers("extra");
        fs::write(
            home.join(".claude.json"),
            r#"{ "mcpServers": { "figma": { "type": "http", "url": "https://mcp.figma.com/mcp" } } }"#,
        )
        .unwrap();
        let extra = home.join(".claude").join(".claude.json");
        fs::write(
            &extra,
            r#"{ "mcpServers": {
                "figma": { "type": "http", "url": "https://mcp.figma.com/mcp" },
                "term": { "type": "http", "url": "https://term.example.org/mcp" }
            } }"#,
        )
        .unwrap();
        roots.claude_json_extra = Some(extra);
        let fake = |name: &str| Some(PathBuf::from(format!("/fake/{name}")));

        // Only in the second file: Claude Code is still a target, written to
        // ~/.claude.json (no CLAUDE_CONFIG_DIR for the child).
        let plan = plan_with(&roots, &[], &pick("term"), &[], &fake).unwrap();
        let claude = plan
            .steps()
            .iter()
            .position(|s| s.agent == Agent::ClaudeCode)
            .expect("Claude Code is a target");
        assert_eq!(plan.steps()[claude].kind, PlanKind::Write);
        let run = plan.runs[claude].as_ref().unwrap();
        assert!(run.env.contains(&("CLAUDE_CONFIG_DIR".to_owned(), None)));

        // In ~/.claude.json already: nothing to do for Claude Code.
        let plan = plan_with(&roots, &[], &pick("figma"), &[Agent::ClaudeCode], &fake).unwrap();
        assert_eq!(plan.steps()[0].kind, PlanKind::Skip);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn different_servers_under_one_name_need_an_agent() {
        let (home, roots) = home_with_servers("ambiguous");
        fs::write(
            home.join(".codex").join("config.toml"),
            "[mcp_servers.docs]\nurl = \"https://other.example.com/mcp\"\n",
        )
        .unwrap();
        let fake = |name: &str| Some(PathBuf::from(format!("/fake/{name}")));
        let err = plan_with(&roots, &[], &pick("docs"), &[], &fake).unwrap_err();
        assert!(matches!(err, Error::AmbiguousServer { ref choices, .. } if choices.len() == 2));
        let picked = McpPick {
            name: "docs".into(),
            agent: Some(Agent::Cursor),
        };
        let plan = plan_with(&roots, &[], &picked, &[Agent::Codex], &fake).unwrap();
        assert_eq!(plan.source().agent, Agent::Cursor);
        assert!(plan.steps()[0]
            .detail
            .contains("different server named docs"));
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn apply_runs_verifies_and_reports() {
        let (home, roots) = home_with_servers("apply");
        let bin = home.join("bin");
        // `codex mcp add <name> --url <url>`: appends what real Codex would write.
        script(
            &bin,
            "codex",
            r#"printf '\n[mcp_servers.%s]\nurl = "%s"\n' "$3" "$5" >> "$CODEX_HOME/config.toml""#,
        );
        // Claims success and writes nothing.
        script(&bin, "claude", "echo added");
        let find = |name: &str| Some(bin.join(name));

        let plan = plan_with(
            &roots,
            &[],
            &pick("docs"),
            &[Agent::Codex, Agent::ClaudeCode, Agent::Cursor],
            &find,
        )
        .unwrap();
        assert_eq!(plan.writes(), 2);
        let report = apply_mcp_copy(&plan);
        let outcomes: Vec<Outcome> = report.results.iter().map(|r| r.outcome).collect();
        assert_eq!(
            outcomes,
            vec![Outcome::Done, Outcome::Failed, Outcome::Skipped]
        );
        assert!(report.results[0].detail.ends_with("config.toml"));
        assert!(report.results[1].detail.contains("does not list docs"));
        assert_eq!((report.done(), report.failed()), (1, 1));

        // Applying the same plan again finds it there.
        let again = apply_mcp_copy(&plan);
        assert_eq!(again.results[0].outcome, Outcome::Skipped);

        // A source that changed after the dry run is not copied.
        let plan = plan_with(&roots, &[], &pick("pw"), &[Agent::ClaudeCode], &find).unwrap();
        fs::write(
            home.join(".cursor").join("mcp.json"),
            r#"{ "mcpServers": { "pw": { "command": "npx", "args": ["other"] } } }"#,
        )
        .unwrap();
        let report = apply_mcp_copy(&plan);
        assert_eq!(report.results[0].outcome, Outcome::Refused);
        assert!(report.results[0]
            .detail
            .contains("changed since the dry run"));
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn gemini_writes_where_yardmaster_reads() {
        let (home, roots) = home_with_servers("gemini");
        fs::create_dir_all(home.join(".gemini")).unwrap();
        let bin = home.join("bin");
        // `gemini mcp add --scope user --transport http <name> <url>`: writes what real
        // Gemini CLI would, under `$GEMINI_CLI_HOME/.gemini`.
        script(
            &bin,
            "gemini",
            r#"[ "$3 $4 $5 $6" = "--scope user --transport http" ] || exit 3
printf '{"mcpServers":{"%s":{"url":"%s","type":"http"}}}' "$7" "$8" > "$GEMINI_CLI_HOME/.gemini/settings.json""#,
        );
        let find = |name: &str| Some(bin.join(name));
        let plan = plan_with(&roots, &[], &pick("docs"), &[Agent::GeminiCli], &find).unwrap();
        assert_eq!(plan.writes(), 1);
        let report = apply_mcp_copy(&plan);
        assert_eq!(report.results[0].outcome, Outcome::Done, "{report:?}");
        assert!(report.results[0].detail.ends_with("settings.json"));
        assert_eq!(
            apply_mcp_copy(&plan).results[0].outcome,
            Outcome::Skipped,
            "found on the second run"
        );

        let dashed = home.join(".cursor").join("mcp.json");
        fs::write(
            &dashed,
            r#"{ "mcpServers": { "odd": { "command": "-x" } } }"#,
        )
        .unwrap();
        let plan = plan_with(&roots, &[], &pick("odd"), &[Agent::GeminiCli], &find).unwrap();
        assert_eq!(plan.steps()[0].kind, PlanKind::Refuse);
        assert!(plan.steps()[0].detail.contains("as an option"));
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn qwen_writes_where_yardmaster_reads_and_never_replaces() {
        let (home, roots) = home_with_servers("qwen");
        fs::create_dir_all(home.join(".qwen")).unwrap();
        let bin = home.join("bin");
        // `qwen mcp add --scope user --transport http <name> <url>`: writes what real
        // Qwen Code would, in `$QWEN_HOME/settings.json`.
        script(
            &bin,
            "qwen",
            r#"[ "$3 $4 $5 $6" = "--scope user --transport http" ] || exit 3
printf '{"mcpServers":{"%s":{"httpUrl":"%s"}}}' "$7" "$8" > "$QWEN_HOME/settings.json""#,
        );
        let find = |name: &str| Some(bin.join(name));
        let plan = plan_with(&roots, &[], &pick("docs"), &[Agent::QwenCode], &find).unwrap();
        assert_eq!(plan.writes(), 1, "{:?}", plan.steps());
        let report = apply_mcp_copy(&plan);
        assert_eq!(report.results[0].outcome, Outcome::Done, "{report:?}");
        assert!(report.results[0].detail.ends_with("settings.json"));
        assert_eq!(apply_mcp_copy(&plan).results[0].outcome, Outcome::Skipped);

        // `qwen mcp add` would replace a different server of that name: refused, and
        // also when it appears between the dry run and the apply.
        fs::write(
            home.join(".qwen").join("settings.json"),
            r#"{"mcpServers":{"docs":{"httpUrl":"https://other.example/mcp"}}}"#,
        )
        .unwrap();
        let picked = McpPick {
            name: "docs".into(),
            agent: Some(Agent::Cursor),
        };
        let refused = plan_with(&roots, &[], &picked, &[Agent::QwenCode], &find).unwrap();
        assert_eq!(refused.steps()[0].kind, PlanKind::Refuse);
        assert!(refused.steps()[0]
            .detail
            .contains("different server named docs"));
        let report = apply_mcp_copy(&plan);
        assert_eq!(report.results[0].outcome, Outcome::Refused, "{report:?}");
        let _ = fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn pi_writes_where_yardmaster_reads_and_never_replaces() {
        let (home, roots) = home_with_servers("pi");
        let agent_dir = home.join(".pi").join("agent");
        fs::create_dir_all(&agent_dir).unwrap();
        let bin = home.join("bin");
        // `pi mcp add <name> -- <command> <args…>`: writes what real Pi would, in
        // `$PI_CODING_AGENT_DIR/mcp.json`.
        script(
            &bin,
            "pi",
            r#"[ "$1 $2 $4 $5 $6 $7" = "mcp add -- npx -y @playwright/mcp" ] || exit 3
printf '{"mcpServers":{"%s":{"command":"npx","args":["-y","@playwright/mcp"]}}}' "$3" > "$PI_CODING_AGENT_DIR/mcp.json""#,
        );
        let find = |name: &str| Some(bin.join(name));
        let plan = plan_with(&roots, &[], &pick("pw"), &[Agent::Pi], &find).unwrap();
        assert_eq!(plan.writes(), 1, "{:?}", plan.steps());
        let report = apply_mcp_copy(&plan);
        assert_eq!(report.results[0].outcome, Outcome::Done, "{report:?}");
        assert!(report.results[0].detail.ends_with("mcp.json"));

        // Pi counts `p-w` and `p_w` as one name, and `pi mcp add` replaces: a
        // different server under the other spelling blocks the copy.
        fs::write(
            agent_dir.join("mcp.json"),
            r#"{"mcpServers":{"d_ocs":{"url":"https://other.example/mcp"}}}"#,
        )
        .unwrap();
        fs::write(
            home.join(".cursor").join("mcp.json"),
            r#"{"mcpServers":{"d-ocs":{"url":"https://docs.example.com/mcp"},
                "old":{"type":"sse","url":"https://o.example/sse"}}}"#,
        )
        .unwrap();
        let plan = plan_with(&roots, &[], &pick("d-ocs"), &[Agent::Pi], &find).unwrap();
        assert_eq!(plan.steps()[0].kind, PlanKind::Refuse, "{:?}", plan.steps());
        let plan = plan_with(&roots, &[], &pick("old"), &[Agent::Pi], &find).unwrap();
        assert!(plan.steps()[0].detail.contains("streamable HTTP only"));
        let _ = fs::remove_dir_all(&home);
    }
}
