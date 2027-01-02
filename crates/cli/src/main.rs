//! `yardmaster` command line interface.

mod activity;
mod check;
mod config;
mod history;
mod hygiene;
mod install;
mod portmeta;
mod reclaim;
mod relay;
mod rules;
mod selfmcp;
mod settings;
mod skills;
mod space;
mod spotlight;
mod ui;
mod usage;
mod write;

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{bail, Context};
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use comfy_table::{Cell, CellAlignment, Table};
use yardmaster_core::{
    free_port, kill_safely, BindScope, Confidence, Config, Discovery, KillOptions, KillOutcome,
    OrphanReason, PortEntry, Protocol, Snapshot, Verdict, VerdictContext,
};

#[derive(Parser)]
#[command(
    name = "yardmaster",
    version,
    about = "Mission control for the AI coding agents on your machine",
    long_about = "Mission control for the AI coding agents on your machine.\n\n\
Which sessions run and what they hold, what their data takes on disk and how to\n\
reclaim it, past conversations, tokens and plan limits, what each agent loads,\n\
and credentials left behind. Local ports are one view of it. Nothing is sent\n\
anywhere unless a command says so; nothing is stopped or deleted without --yes."
)]
struct Cli {
    /// Emit JSON instead of human-readable output
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// List listening ports (the default command)
    ///
    /// Each port with its process, project, framework, git branch, and agent. Ports you
    /// hid with `yardmaster hide` are left out unless --all.
    List {
        /// Include system daemons, editors, and other users' processes
        #[arg(long)]
        all: bool,
        /// Include UDP sockets as well as TCP listeners
        #[arg(long)]
        udp: bool,
    },
    /// Who holds a port, and what to do about it
    ///
    /// Everything known about the process on a port, with a verdict: bind, reuse,
    /// stop then retry, or use another port.
    Whois {
        /// TCP port number
        port: u16,
    },
    /// Stop the process listening on a port
    ///
    /// Graceful (SIGTERM, wait, verify); add --force to escalate. Protected processes
    /// are refused unless --allow-protected.
    Kill {
        /// TCP port number
        port: u16,
        /// Seconds to wait after the graceful signal before giving up (or forcing)
        #[arg(long, default_value = "3")]
        grace: u64,
        /// Escalate to SIGKILL / taskkill /F when the process ignores the graceful stop
        #[arg(long)]
        force: bool,
        /// Only signal the listener, not its child processes
        #[arg(long)]
        no_tree: bool,
        /// Allow killing databases, Docker, editors, and other protected processes
        #[arg(long)]
        allow_protected: bool,
    },
    /// Print a port nobody is listening on
    ///
    /// With --stable, the folder's own port: the same one every run while it is free.
    FreePort {
        /// Start of the search range
        #[arg(long, default_value_t = free_port::DEFAULT_RANGE.0)]
        from: u16,
        /// End of the search range
        #[arg(long, default_value_t = free_port::DEFAULT_RANGE.1)]
        to: u16,
        /// Print the folder's own port instead: the same one every run while it is free
        /// (or already held by a server running from that folder)
        #[arg(long)]
        stable: bool,
        /// With --stable: the folder to derive the port from (default: the current folder)
        #[arg(long, requires = "stable", value_name = "PATH")]
        dir: Option<PathBuf>,
    },
    /// Show or change Yardmaster's own settings
    ///
    /// Without a subcommand, prints the config file path and contents (labels, pins,
    /// hidden ports, protected names, app settings). `get` and `set` take the same
    /// scalar settings as the app's Settings; `protect` edits the extra protected
    /// process names.
    Settings {
        #[command(subcommand)]
        action: Option<settings::SettingsAction>,
    },
    /// Give a port a name of your own (shown in `list` and in the app)
    ///
    /// The label is kept in Yardmaster's config under the same key the app uses.
    /// `--clear` removes it.
    Label {
        /// Port number
        port: u16,
        /// The label text
        #[arg(conflicts_with = "clear", required_unless_present = "clear")]
        text: Option<String>,
        /// Remove the label instead
        #[arg(long)]
        clear: bool,
        /// A UDP port instead of TCP
        #[arg(long)]
        udp: bool,
    },
    /// Pin a port so the app keeps it on top
    Pin {
        /// Port number
        port: u16,
        /// A UDP port instead of TCP
        #[arg(long)]
        udp: bool,
    },
    /// Remove a port's pin
    Unpin {
        /// Port number
        port: u16,
        /// A UDP port instead of TCP
        #[arg(long)]
        udp: bool,
    },
    /// Hide a port from `list` and the app
    Hide {
        /// Port number
        port: u16,
        /// A UDP port instead of TCP
        #[arg(long)]
        udp: bool,
    },
    /// Show a hidden port again
    Unhide {
        /// Port number
        port: u16,
        /// A UDP port instead of TCP
        #[arg(long)]
        udp: bool,
    },
    /// What the agents load from disk
    ///
    /// MCP servers, skills, rule files, hooks, permissions, and what deserves a look
    /// (read-only, no network).
    Config {
        /// Only these sections (repeatable or comma-separated; default is everything)
        #[arg(long, value_enum, value_delimiter = ',')]
        what: Vec<config::What>,
        /// Only this folder's project-level files, plus user-level ones
        #[arg(long)]
        project: Option<PathBuf>,
        /// Only this agent's settings
        #[arg(long, value_enum)]
        agent: Option<CliAgent>,
        /// Show at most this many rows per table (0 shows all)
        #[arg(long, default_value_t = 0)]
        limit: usize,
        /// Also count how often each MCP server and skill was used in the last 30
        /// days, from the transcripts (reads them all: slower; counts only)
        #[arg(long)]
        usage: bool,
    },
    /// Find credentials agents left on disk (masked)
    ///
    /// Looks in transcripts, tool output, edit snapshots, and config files. Previews
    /// are masked, never the value; exits 2 when a high-confidence credential is found.
    /// `hygiene risks` lists risky actions across every agent and session instead.
    #[command(args_conflicts_with_subcommands = true)]
    Hygiene {
        #[command(subcommand)]
        action: Option<hygiene::HygieneAction>,
        /// Only this agent's sessions
        #[arg(long, value_enum)]
        agent: Option<CliAgent>,
        /// Scan only the stored sessions, not the config files
        #[arg(long, conflicts_with = "config_only")]
        sessions_only: bool,
        /// Scan only the config files, not the sessions
        #[arg(long)]
        config_only: bool,
        /// Show the places of at most this many credentials (0 shows all)
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Show the places of every credential
        #[arg(long)]
        all: bool,
        /// Mark credentials that are new compared with the app's record of full scans
        /// (a NEW column; `is_new` in --json). Only reads the record, never writes it.
        /// Exits 2 only for a new high-confidence credential, or for any when nothing
        /// is on record yet.
        #[arg(long)]
        since_last: bool,
    },
    /// What one session did
    ///
    /// Commands run, files written and read, URLs fetched, and risky actions, with the
    /// command that resumes it.
    Audit {
        /// The start of a session id (as shown by `yardmaster sessions`)
        session: String,
        /// Only the summary and the risky actions
        #[arg(long)]
        risky: bool,
    },
    /// Copy MCP servers between agents, or check that they start
    ///
    /// A copy is a dry run unless --yes and runs each agent's own CLI.
    Mcp {
        #[command(subcommand)]
        action: write::McpAction,
    },
    /// Search, install, and share agent skills
    ///
    /// Install a skill from GitHub into ~/.agents/skills (previewed first), and share
    /// skills with the agents as symbolic links.
    Skills {
        #[command(subcommand)]
        action: write::SkillsAction,
    },
    /// Show, edit, restore, or fix agent instruction files
    ///
    /// CLAUDE.md, AGENTS.md, GEMINI.md: every change is a dry run first and backs the
    /// file up.
    Rules {
        #[command(subcommand)]
        action: rules::RulesAction,
    },
    /// Stop orphaned dev servers
    ///
    /// Orphans: the agent session ended or the working directory was deleted. A dry
    /// run unless --yes.
    Clean {
        /// Actually stop them; without this flag only a dry run is printed
        #[arg(long)]
        yes: bool,
        /// Escalate to SIGKILL / taskkill /F when a process ignores the graceful stop
        #[arg(long)]
        force: bool,
        /// Seconds to wait after the graceful signal before giving up (or forcing)
        #[arg(long, default_value_t = 3)]
        grace: u64,
    },
    /// Agent sessions running right now
    ///
    /// What each holds (processes, memory, ports), and what ended sessions left behind.
    Now,
    /// Stop processes left behind by ended agent sessions
    ///
    /// A dry run unless --yes.
    Sweep {
        /// Actually stop them; without this flag only a dry run is printed
        #[arg(long)]
        yes: bool,
        /// Escalate to SIGKILL / taskkill /F when a process ignores the graceful stop
        #[arg(long)]
        force: bool,
        /// Seconds to wait after the graceful signal before giving up (or forcing)
        #[arg(long, default_value_t = 3)]
        grace: u64,
    },
    /// End a running agent session and its processes
    ///
    /// Graceful; add --force to escalate.
    End {
        /// The agent's PID or the start of its session id (as shown by `yardmaster now`)
        session: String,
        /// Escalate to SIGKILL / taskkill /F when a process ignores the graceful stop
        #[arg(long)]
        force: bool,
        /// Seconds to wait after the graceful signal before giving up (or forcing)
        #[arg(long, default_value_t = 3)]
        grace: u64,
    },
    /// Bring a running session's terminal to the front
    ///
    /// The exact tab when the terminal can be asked, else its window.
    Focus {
        /// The agent's PID or the start of its session id (as shown by `yardmaster now`)
        target: String,
    },
    /// List stored agent sessions, newest first
    ///
    /// The ID column is what `export`, `audit`, and `prune --session` take.
    Sessions {
        /// Only sessions of this agent
        #[arg(long, value_enum)]
        agent: Option<CliAgent>,
        /// Show at most this many sessions (0 shows all)
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Add a RESUME column with the command that reopens each session
        #[arg(long)]
        resume: bool,
    },
    /// What development left on this disk: caches, Xcode, SDKs, models
    ///
    /// Measures dev data by group and target and says how safe each is to remove.
    /// With --clean, plans moving items to the Trash (a dry run unless --yes); anything
    /// in use or written in the last 10 minutes stays.
    Reclaim {
        /// Only this group (agent_data, xcode, android, package_caches, toolchains,
        /// test_browsers, editors, local_ai, containers, projects, downloads, app_caches)
        #[arg(long, value_parser = space::parse_group)]
        group: Option<yardmaster_space::Group>,
        /// Only this target id (e.g. npm-cache); prints its handoff when it is cleaned elsewhere
        #[arg(long)]
        target: Option<String>,
        /// List each target's items, largest first
        #[arg(long)]
        items: bool,
        /// Measuring threads (0 picks a default)
        #[arg(long, default_value_t = 0)]
        threads: usize,
        /// Plan moving to the Trash: the safe items (of --group), or every item of
        /// --target that may move
        #[arg(long)]
        clean: bool,
        /// With --clean and --target: only this item (its name or path); repeatable
        #[arg(long = "item", requires = "clean")]
        item: Vec<String>,
        /// With --clean: actually move them; without it only a dry run is printed
        #[arg(long, requires = "clean")]
        yes: bool,
    },
    /// Which dev folders Spotlight indexes, and keeping chosen ones out (macOS)
    ///
    /// Lists dev folders with how many items Spotlight holds from each. Folders you
    /// choose (`exclude`) go on Spotlight's own privacy list only on `apply --yes`;
    /// nothing is chosen by default and `off` puts every folder back. Your own entries
    /// on the list are never touched.
    Spotlight {
        #[command(subcommand)]
        action: Option<spotlight::SpotlightAction>,
    },
    /// List what Yardmaster moved to the Trash, or put it back
    Trash {
        #[command(subcommand)]
        action: Option<space::TrashAction>,
    },
    /// Move old sessions, caches, and worktrees to the Trash
    ///
    /// A dry run unless --yes. Anything running or recently written is never touched; a
    /// worktree moves only when git has all of its work.
    Prune {
        /// Items whose newest file is older than this (e.g. 30d, 2w, 12h)
        #[arg(long, value_parser = reclaim::parse_age)]
        older_than: Option<u64>,
        /// What to look at: sessions, caches, worktrees, or all (comma-separated)
        #[arg(long, value_enum, value_delimiter = ',', default_value = "sessions")]
        what: Vec<reclaim::What>,
        /// Only sessions of this agent
        #[arg(long, value_enum)]
        agent: Option<CliAgent>,
        /// Only items of this folder or below it (sessions that ran there, worktrees of
        /// a repository there)
        #[arg(long)]
        project: Option<PathBuf>,
        /// Only this session (id or its first characters); repeatable
        #[arg(long = "session")]
        sessions: Vec<String>,
        /// Actually move them; without this flag only a dry run is printed
        #[arg(long)]
        yes: bool,
    },
    /// List, restore, or empty the archive
    ///
    /// Batches Yardmaster pruned before it moved to the Trash, and what the agents
    /// archived themselves.
    Archive {
        #[command(subcommand)]
        action: Option<reclaim::ArchiveAction>,
    },
    /// Find stored conversations that mention some text
    ///
    /// Prompts and replies, not tool output; matching is case-insensitive.
    Search {
        /// The text to look for
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
        /// Only sessions of this agent
        #[arg(long, value_enum)]
        agent: Option<CliAgent>,
        /// Show at most this many sessions, newest first (0 shows all)
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Tokens agents used, and plan limits
    ///
    /// Per day, agent, project, model, or session, from local files (no network),
    /// followed by the last known limits.
    Usage {
        /// Local calendar days to cover, today included (0 covers everything)
        #[arg(long, default_value_t = 7)]
        days: u32,
        /// How to break the period down
        #[arg(long, value_enum, default_value_t = usage::By::Day)]
        by: usage::By,
        /// Only sessions of this agent
        #[arg(long, value_enum)]
        agent: Option<CliAgent>,
        /// Only sessions that ran in this folder or below it
        #[arg(long)]
        project: Option<PathBuf>,
        /// Show at most this many rows (0 shows all)
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Plan limits kept on this machine
    ///
    /// The 5-hour and weekly windows: Codex from its latest rollout, Claude Code from
    /// what its source kept, Cursor and Gemini from their last reading.
    Limits {
        #[command(subcommand)]
        action: Option<usage::LimitsAction>,
    },
    /// Print one stored session as Markdown
    ///
    /// Secrets are masked unless --no-redact.
    Export {
        /// The session id or its first characters (as shown by `yardmaster sessions`)
        session: String,
        /// Write to this file instead of stdout; an existing file is never overwritten
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Keep the text exactly as stored, including any secrets in it
        #[arg(long)]
        no_redact: bool,
    },
    /// List what you typed into agents
    ///
    /// Newest first, across agents and projects, secrets masked. Agents without a
    /// prompt history show each session's first prompt.
    Prompts {
        /// Only prompts containing this text (case-insensitive)
        query: Vec<String>,
        /// Only prompts typed into this agent
        #[arg(long, value_enum)]
        agent: Option<CliAgent>,
        /// Only prompts typed in this folder or below it
        #[arg(long)]
        project: Option<PathBuf>,
        /// Days to cover, up to now (0 covers everything)
        #[arg(long, default_value_t = 30)]
        days: u32,
        /// Show at most this many prompts (0 shows all)
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
    /// Shell commands and files agents touched
    ///
    /// The commands agents ran (with risk flags) or the files they wrote and edited,
    /// across sessions, secrets masked.
    Activity {
        /// Shell commands, newest first (the default)
        #[arg(long, conflicts_with = "files")]
        commands: bool,
        /// Files written or edited, per project
        #[arg(long)]
        files: bool,
        /// Only sessions of this agent
        #[arg(long, value_enum)]
        agent: Option<CliAgent>,
        /// Only sessions that ran in this folder or below it
        #[arg(long)]
        project: Option<PathBuf>,
        /// Days to cover, up to now (0 covers everything)
        #[arg(long, default_value_t = 30)]
        days: u32,
        /// Only commands with a risk flag
        #[arg(long, conflicts_with = "files")]
        risky: bool,
        /// Only commands, or file paths, containing this text (case-insensitive)
        #[arg(long)]
        query: Option<String>,
        /// Show at most this many commands, or files per project (0 shows all)
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(crate) enum CliAgent {
    Claude,
    Codex,
    Gemini,
    Opencode,
    Cursor,
    Antigravity,
    Pi,
    #[value(alias = "qwen-code")]
    Qwen,
    #[value(alias = "kimi-code")]
    Kimi,
}

impl CliAgent {
    pub(crate) fn agent(self) -> yardmaster_core::Agent {
        match self {
            Self::Claude => yardmaster_core::Agent::ClaudeCode,
            Self::Codex => yardmaster_core::Agent::Codex,
            Self::Gemini => yardmaster_core::Agent::GeminiCli,
            Self::Opencode => yardmaster_core::Agent::OpenCode,
            Self::Cursor => yardmaster_core::Agent::Cursor,
            Self::Antigravity => yardmaster_core::Agent::Antigravity,
            Self::Pi => yardmaster_core::Agent::Pi,
            Self::Qwen => yardmaster_core::Agent::QwenCode,
            Self::Kimi => yardmaster_core::Agent::KimiCode,
        }
    }

    pub(crate) fn matches(self, agent: &yardmaster_core::Agent) -> bool {
        self.agent() == *agent
    }
}

/// The groups `--help` lists the commands under, in this order.
const HELP_GROUPS: &[(&str, &[&str])] = &[
    (
        "Ports",
        &[
            "list",
            "whois",
            "kill",
            "free-port",
            "clean",
            "label",
            "pin",
            "unpin",
            "hide",
            "unhide",
        ],
    ),
    ("Agents now", &["now", "sweep", "end", "focus"]),
    (
        "Reclaim",
        &["reclaim", "prune", "trash", "archive", "spotlight"],
    ),
    (
        "History",
        &["sessions", "search", "export", "prompts", "activity"],
    ),
    ("Usage and limits", &["usage", "limits"]),
    ("Config and writes", &["config", "mcp", "skills", "rules"]),
    ("Hygiene", &["hygiene", "audit"]),
    ("Settings", &["settings"]),
];

/// The command list for `--help`: clap prints subcommands in one flat list, so the
/// groups are written out here from each command's own one-line summary.
fn grouped_help(command: &clap::Command) -> String {
    let width = command
        .get_subcommands()
        .map(|c| c.get_name().len())
        .max()
        .unwrap_or(0);
    let mut out = String::new();
    for (group, names) in HELP_GROUPS {
        let _ = writeln!(out, "{group}:");
        for name in *names {
            let about = command
                .find_subcommand(name)
                .and_then(|c| c.get_about())
                .map(ToString::to_string)
                .unwrap_or_default();
            let _ = writeln!(out, "  {name:<width$}  {about}");
        }
        out.push('\n');
    }
    out.push_str("Run `yardmaster <command> --help` for the details of one command.");
    out
}

/// The parsed command line, with the grouped command list in the top-level help.
fn parse_cli() -> Cli {
    let command = Cli::command();
    let groups = grouped_help(&command);
    let command = command
        .help_template(
            "{about-with-newline}\n{usage-heading} {usage}\n\nOptions:\n{options}{after-help}",
        )
        .after_help(groups);
    let mut matches = command.get_matches();
    Cli::from_arg_matches_mut(&mut matches).unwrap_or_else(|e| e.exit())
}

/// The stack the commands run on. Windows gives the main thread 1 MiB, which clap's
/// parser and the larger commands overflow in a debug build; this is what Linux gives.
const STACK: usize = 8 * 1024 * 1024;

fn main() -> ExitCode {
    ui::exit_quietly_on_closed_pipe();
    let result = match std::thread::Builder::new()
        .name("yardmaster".into())
        .stack_size(STACK)
        .spawn(run)
    {
        Ok(worker) => worker
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
        Err(error) => Err(error.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        // A reader that went away (`yardmaster config | head`) is not a failure.
        Err(error) if ui::is_broken_pipe(&error) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:?}");
            ExitCode::FAILURE
        }
    }
}

#[allow(clippy::too_many_lines)] // one flat dispatch arm per command
fn run() -> anyhow::Result<()> {
    let cli = parse_cli();
    let json = cli.json;
    match cli.command.unwrap_or(Command::List {
        all: false,
        udp: false,
    }) {
        Command::List { all, udp } => list(json, all, udp),
        Command::Whois { port } => whois(json, port),
        Command::Kill {
            port,
            grace,
            force,
            no_tree,
            allow_protected,
        } => {
            let options = KillOptions {
                grace: Duration::from_secs(grace),
                force_after_grace: force,
                kill_tree: !no_tree,
                allow_protected,
                protected: Config::load()?.protected,
            };
            kill(json, port, &options)
        }
        Command::FreePort {
            from,
            to,
            stable,
            dir,
        } => free_port_command(json, from, to, stable, dir),
        Command::Clean { yes, force, grace } => clean(json, yes, force, grace),
        Command::Now => now(json),
        Command::Sweep { yes, force, grace } => sweep(json, yes, force, grace),
        Command::End {
            session,
            force,
            grace,
        } => end(json, &session, force, grace),
        Command::Focus { target } => focus(json, &target),
        Command::Sessions {
            agent,
            limit,
            resume,
        } => {
            sessions(json, agent, limit, resume);
            Ok(())
        }
        Command::Prune {
            older_than,
            what,
            agent,
            project,
            sessions,
            yes,
        } => reclaim::prune(
            json,
            reclaim::scope(&what),
            older_than,
            agent,
            project,
            &sessions,
            yes,
        ),
        Command::Archive { action } => reclaim::archive(json, action),
        Command::Reclaim {
            clean: true,
            group,
            target,
            item,
            yes,
            ..
        } => space::clean(json, group, target.as_deref(), &item, yes),
        Command::Reclaim {
            group,
            target,
            items,
            threads,
            ..
        } => space::reclaim(json, group, target.as_deref(), items, threads),
        Command::Spotlight { action } => spotlight::run(json, action),
        Command::Trash { action } => space::trash(json, action),
        Command::Search {
            query,
            agent,
            limit,
        } => history::search(json, &query, agent, limit),
        Command::Export {
            session,
            output,
            no_redact,
        } => history::export(json, &session, output, no_redact),
        Command::Prompts {
            query,
            agent,
            project,
            days,
            limit,
        } => activity::prompts(json, &query, agent, project, days, limit),
        Command::Activity {
            commands: _,
            files,
            agent,
            project,
            days,
            risky,
            query,
            limit,
        } => activity::activity(
            json,
            if files {
                activity::Show::Files
            } else {
                activity::Show::Commands
            },
            agent,
            project,
            days,
            risky,
            query,
            limit,
        ),
        Command::Usage {
            days,
            by,
            agent,
            project,
            limit,
        } => usage::run(json, days, by, agent, project, limit),
        Command::Limits { action } => usage::limits_command(json, action),
        Command::Config {
            what,
            project,
            agent,
            limit,
            usage,
        } => config::run(json, &what, project, agent, limit, usage),
        Command::Hygiene {
            action: Some(hygiene::HygieneAction::Risks { days, agent, limit }),
            ..
        } => hygiene::risks(json, days, agent, limit),
        Command::Hygiene {
            action: None,
            agent,
            sessions_only,
            config_only,
            limit,
            all,
            since_last,
        } => hygiene::secrets(
            json,
            agent,
            hygiene::Scope::from_flags(sessions_only, config_only),
            limit,
            all,
            since_last,
        ),
        Command::Audit { session, risky } => hygiene::audit(json, &session, risky),
        Command::Mcp { action } => write::run_mcp(json, action),
        Command::Skills { action } => write::run_skills(json, action),
        Command::Rules { action } => rules::run(json, action),
        Command::Settings { action } => settings::run(json, action),
        Command::Label {
            port,
            text,
            clear,
            udp,
        } => portmeta::label(json, port, udp, text.as_deref(), clear),
        Command::Pin { port, udp } => portmeta::flag(json, port, udp, portmeta::Flag::Pin, true),
        Command::Unpin { port, udp } => portmeta::flag(json, port, udp, portmeta::Flag::Pin, false),
        Command::Hide { port, udp } => portmeta::flag(json, port, udp, portmeta::Flag::Hide, true),
        Command::Unhide { port, udp } => {
            portmeta::flag(json, port, udp, portmeta::Flag::Hide, false)
        }
    }
}

fn free_port_command(
    json: bool,
    from: u16,
    to: u16,
    stable: bool,
    dir: Option<PathBuf>,
) -> anyhow::Result<()> {
    if from == 0 || to == 0 {
        bail!("--from and --to must be between 1 and 65535");
    }
    if from > to {
        bail!("--from must not exceed --to");
    }
    let snapshot = take_snapshot()?;
    if !stable {
        let port = free_port::find(&snapshot, from, to)?;
        if json {
            println!("{}", serde_json::json!({ "port": port }));
        } else {
            println!("{port}");
        }
        return Ok(());
    }
    let dir = match dir {
        Some(dir) => dir,
        None => std::env::current_dir().context("could not read the current folder")?,
    };
    let found = free_port::stable(&snapshot, &dir, from, to)?;
    if json {
        println!("{}", serde_json::to_string(&found)?);
    } else {
        println!("{}", found.port);
        if found.running_here {
            eprintln!(
                "note: a server running from {} already holds tcp/{}",
                dir.display(),
                found.port
            );
        }
    }
    Ok(())
}

/// One live scan with ports joined in. `cpu` primes a first scan so CPU percentages
/// mean something (they are deltas between two refreshes).
fn live_scan(cpu: bool) -> anyhow::Result<yardmaster_agents::LiveScan> {
    let snapshot = take_snapshot()?;
    let mut scanner = yardmaster_agents::LiveScanner::new();
    scanner.set_protected(Config::load()?.protected);
    if cpu {
        let _ = scanner.scan(None);
        std::thread::sleep(Duration::from_millis(300));
    }
    Ok(scanner.scan(Some(&snapshot)))
}

fn now(json: bool) -> anyhow::Result<()> {
    let live = live_scan(true)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&live)?);
        return Ok(());
    }
    if live.sessions.is_empty() {
        println!("No agent sessions running.");
    } else {
        print_sessions(&live);
    }
    if !live.leftovers.is_empty() {
        println!();
        print_leftovers(&live.leftovers);
        let sweepable = live.leftovers.iter().filter(|l| l.sweepable()).count();
        if sweepable > 0 {
            println!("`yardmaster sweep --yes` stops the {sweepable} marked \"ended\".");
        }
    }
    Ok(())
}

/// One row of `yardmaster now`. The ID cell is the start of the session id that `end` and
/// `focus` accept, as in `yardmaster sessions`; it is empty when the id is not known.
fn live_session_row(s: &yardmaster_agents::LiveSession) -> Vec<String> {
    let project = s
        .cwd
        .as_deref()
        .and_then(std::path::Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let project = match &s.worktree {
        Some(w) => format!(
            "{project} · worktree {}",
            w.branch
                .as_deref()
                .map_or_else(|| "(detached)".to_string(), |b| truncate(b, 28))
        ),
        None => project,
    };
    let terminal = s
        .terminal
        .as_ref()
        .map(|t| t.label.clone())
        .unwrap_or_default();
    let ports = s
        .footprint
        .ports
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(" ");
    vec![
        s.agent.label(),
        s.pid.to_string(),
        s.session_id
            .as_deref()
            .map(|id| id.chars().take(8).collect())
            .unwrap_or_default(),
        project,
        terminal,
        truncate(s.title.as_deref().unwrap_or_default(), 40),
        status_label(s.status).to_string(),
        s.footprint.pids.len().to_string(),
        human_bytes(s.footprint.memory_bytes),
        format!("{:.1}%", s.footprint.cpu_percent),
        ports,
    ]
}

fn print_sessions(live: &yardmaster_agents::LiveScan) {
    let mut table = ui::table();
    table.set_header([
        "AGENT", "PID", "ID", "PROJECT", "TERMINAL", "TITLE", "STATUS", "PROCS", "MEM", "CPU",
        "PORTS",
    ]);
    for s in &live.sessions {
        table.add_row(live_session_row(s).into_iter().map(Cell::new));
    }
    println!("{table}");
    let waiting = live.waiting();
    let detached: usize = live.sessions.iter().map(|s| s.detached.len()).sum();
    println!(
        "{} agent session{} running{}",
        live.sessions.len(),
        if live.sessions.len() == 1 { "" } else { "s" },
        if waiting > 0 {
            format!(", {waiting} waiting for you")
        } else {
            String::new()
        }
    );
    if live.sessions.iter().any(|s| s.terminal.is_some()) {
        println!("`yardmaster focus <pid>` brings a session's terminal to the front.");
    }
    if detached > 0 {
        println!(
            "{detached} background process tree{} outside the agents' own trees (counted above)",
            if detached == 1 { "" } else { "s" }
        );
    }
}

fn print_leftovers(leftovers: &[yardmaster_agents::Leftover]) {
    let mut table = ui::table();
    table.set_header([
        "FROM", "PID", "COMMAND", "PROJECT", "PROCS", "MEM", "PORTS", "STATE",
    ]);
    for l in leftovers {
        let project = l
            .cwd
            .as_deref()
            .and_then(std::path::Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ports = l
            .footprint
            .ports
            .iter()
            .map(u16::to_string)
            .collect::<Vec<_>>()
            .join(" ");
        table.add_row(vec![
            Cell::new(match &l.session_id {
                Some(id) => format!("{} {id}", l.agent.label()),
                None => l.agent.label(),
            }),
            Cell::new(l.process.pid),
            Cell::new(truncate(&l.command, 48)),
            Cell::new(project),
            Cell::new(l.footprint.pids.len()),
            Cell::new(human_bytes(l.footprint.memory_bytes)),
            Cell::new(ports),
            Cell::new(leftover_state(l)),
        ]);
    }
    println!("Left behind by agent sessions:");
    println!("{table}");
}

fn leftover_state(l: &yardmaster_agents::Leftover) -> String {
    if let Some(matched) = &l.protected {
        return format!("kept (protected: {matched})");
    }
    if !l.process.same_user {
        return "kept (another user)".into();
    }
    match l.reason {
        yardmaster_agents::LeftoverReason::SessionEnded => "ended".into(),
        yardmaster_agents::LeftoverReason::SessionUnknown => {
            "unsure (same agent still running)".into()
        }
    }
}

fn stop_options(force: bool, grace: u64) -> anyhow::Result<KillOptions> {
    Ok(KillOptions {
        grace: Duration::from_secs(grace),
        force_after_grace: force,
        kill_tree: true,
        allow_protected: false,
        protected: Config::load()?.protected,
    })
}

fn sweep(json: bool, yes: bool, force: bool, grace: u64) -> anyhow::Result<()> {
    let live = live_scan(false)?;
    let targets: Vec<&yardmaster_agents::Leftover> =
        live.leftovers.iter().filter(|l| l.sweepable()).collect();
    if !yes {
        if json {
            println!("{}", serde_json::to_string_pretty(&live.leftovers)?);
        } else if live.leftovers.is_empty() {
            println!("Nothing left behind by agent sessions.");
        } else {
            print_leftovers(&live.leftovers);
            println!(
                "{} would be stopped; re-run with --yes to do it.",
                plural(targets.len(), "process tree", "process trees")
            );
        }
        return Ok(());
    }
    let reports = yardmaster_agents::sweep(targets, &stop_options(force, grace)?);
    report_stops(json, &reports, "Nothing to sweep.")
}

/// Find the one live session a PID or session-id prefix names.
fn find_live_session<'a>(
    live: &'a yardmaster_agents::LiveScan,
    wanted: &str,
) -> anyhow::Result<&'a yardmaster_agents::LiveSession> {
    let pid: Option<u32> = wanted.parse().ok();
    let matches: Vec<&yardmaster_agents::LiveSession> = live
        .sessions
        .iter()
        .filter(|s| {
            Some(s.pid) == pid
                || (wanted.len() >= 4
                    && s.session_id
                        .as_deref()
                        .is_some_and(|id| id.starts_with(wanted)))
        })
        .collect();
    match matches.as_slice() {
        [one] => Ok(*one),
        [] => bail!("no running agent session matches '{wanted}' (see `yardmaster now`)"),
        _ => bail!("'{wanted}' matches several sessions; use the PID"),
    }
}

fn focus(json: bool, wanted: &str) -> anyhow::Result<()> {
    let live = live_scan(false)?;
    let session = match find_live_session(&live, wanted) {
        Ok(s) => s,
        Err(e) => {
            if json {
                println!("{}", serde_json::json!({ "error": e.to_string() }));
            } else {
                eprintln!("{e}");
            }
            std::process::exit(1);
        }
    };
    match yardmaster_agents::focus_session(session) {
        Ok(f) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({ "focused": { "what": f.what, "exact": f.exact } })
                );
            } else {
                println!("Brought {} to the front.", f.what);
            }
            Ok(())
        }
        Err(e) => {
            if json {
                println!("{}", serde_json::json!({ "error": e.to_string() }));
            } else {
                eprintln!("{e}");
            }
            std::process::exit(1);
        }
    }
}

fn end(json: bool, wanted: &str, force: bool, grace: u64) -> anyhow::Result<()> {
    let live = live_scan(false)?;
    let session = find_live_session(&live, wanted)?;
    let reports = yardmaster_agents::end_session(session, &stop_options(force, grace)?)?;
    report_stops(json, &reports, "Nothing to stop.")
}

fn report_stops(
    json: bool,
    reports: &[yardmaster_core::StopReport],
    empty: &str,
) -> anyhow::Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(reports)?);
    } else if reports.is_empty() {
        println!("{empty}");
    } else {
        for r in reports {
            println!("{}", summarize_stop(r));
        }
    }
    if reports.iter().any(|r| !r.all_gone()) {
        std::process::exit(1);
    }
    Ok(())
}

fn summarize_stop(report: &yardmaster_core::StopReport) -> String {
    let target = format!(
        "{} (pid {}{})",
        report.process_name,
        report.pid,
        match report.children.len() {
            0 => String::new(),
            n => format!(" and {}", plural(n, "child", "children")),
        }
    );
    let mut out = match &report.outcome {
        KillOutcome::AlreadyGone => format!("{target}: already gone"),
        KillOutcome::Terminated => {
            format!("{target}: stopped gracefully in {} ms", report.elapsed_ms)
        }
        KillOutcome::Forced => format!(
            "{target}: needed a forceful kill ({} ms)",
            report.elapsed_ms
        ),
        KillOutcome::StillRunning => format!(
            "{target}: still running after {} ms (re-run with --force to escalate)",
            report.elapsed_ms
        ),
        KillOutcome::PermissionDenied => format!("{target}: permission denied"),
        KillOutcome::Refused { reason } => format!("{target}: refused ({})", reason.describe()),
    };
    let survivors: Vec<String> = report
        .children
        .iter()
        .filter(|c| {
            matches!(
                c.outcome,
                KillOutcome::StillRunning | KillOutcome::PermissionDenied
            )
        })
        .map(|c| format!("{} ({})", c.name, c.pid))
        .collect();
    if !survivors.is_empty() {
        let _ = write!(out, "\n  children still running: {}", survivors.join(", "));
    }
    out
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn status_label(status: yardmaster_agents::LiveStatus) -> &'static str {
    use yardmaster_agents::LiveStatus as S;
    match status {
        S::Working => "working",
        S::Waiting => "waiting for you",
        S::Idle => "idle",
        S::Unknown => "running",
    }
}

fn sessions(json: bool, agent: Option<CliAgent>, limit: usize, resume: bool) {
    let mut scan = yardmaster_agents::scan_all();
    if let Some(filter) = agent {
        scan.sessions.retain(|s| filter.matches(&s.agent));
    }
    let total = scan.sessions.len();
    let total_bytes = scan.bytes();
    let mut by_agent: Vec<(String, u64)> = Vec::new();
    for s in &scan.sessions {
        let label = s.agent.label();
        match by_agent.iter_mut().find(|(l, _)| *l == label) {
            Some((_, bytes)) => *bytes = bytes.saturating_add(s.bytes),
            None => by_agent.push((label, s.bytes)),
        }
    }
    if limit > 0 {
        scan.sessions.truncate(limit);
    }

    if json {
        match serde_json::to_string_pretty(&scan) {
            Ok(out) => println!("{out}"),
            Err(err) => eprintln!("error: {err}"),
        }
        return;
    }
    if total == 0 {
        println!("No agent sessions found.");
    } else {
        let mut table = ui::table();
        let mut header = vec![
            "AGENT", "ID", "PROJECT", "TITLE", "ACTIVE", "TURNS", "TOKENS", "SIZE",
        ];
        if resume {
            header.push("RESUME");
        }
        table.set_header(header);
        for s in &scan.sessions {
            table.add_row(session_row(s, resume));
        }
        for i in [5, 6, 7] {
            if let Some(column) = table.column_mut(i) {
                column.set_cell_alignment(CellAlignment::Right);
            }
        }
        println!("{table}");
        let split = by_agent
            .iter()
            .map(|(label, bytes)| format!("{label} {}", human_bytes(*bytes)))
            .collect::<Vec<_>>()
            .join(" · ");
        println!(
            "{total} session{} ({} shown), {} on disk: {split}",
            if total == 1 { "" } else { "s" },
            scan.sessions.len(),
            human_bytes(total_bytes),
        );
    }
    for note in &scan.notes {
        eprintln!("note: {note}");
    }
}

fn session_row(s: &yardmaster_agents::Session, resume: bool) -> Vec<Cell> {
    let project = s
        .cwd
        .as_deref()
        .and_then(std::path::Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut parts = Vec::new();
    if let Some(title) = s.title.as_deref().filter(|t| !t.is_empty()) {
        parts.push(truncate(title, 48));
    } else if let Some(prompt) = s.first_prompt.as_deref() {
        parts.push(format!(
            "\"{}\"",
            truncate(&yardmaster_core::redact::strip_control(prompt), 46)
        ));
    }
    if s.subagents > 0 {
        parts.push(format!("+{} sub", s.subagents));
    }
    if s.subagent {
        parts.push("[subagent]".to_owned());
    }
    if s.archived {
        parts.push("[archived]".to_owned());
    }
    let title = parts.join(" ");
    let active = s
        .modified_ms
        .map(|ms| format!("{} ago", human_uptime(ms / 1000)))
        .unwrap_or_default();
    let mut cells = vec![
        Cell::new(s.agent.label()),
        Cell::new(s.id.chars().take(8).collect::<String>()),
        Cell::new(project),
        Cell::new(title),
        Cell::new(active),
        Cell::new(s.turns),
        Cell::new(human_count(s.tokens.total())),
        Cell::new(human_bytes(s.bytes)),
    ];
    if resume {
        cells.push(Cell::new(
            yardmaster_agents::resume_command(s)
                .map(|c| yardmaster_core::redact::strip_control(&c))
                .unwrap_or_default(),
        ));
    }
    cells
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[allow(clippy::cast_precision_loss)] // display only
fn human_count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}k", n as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.1}B", n as f64 / 1e9),
    }
}

fn take_snapshot() -> anyhow::Result<Snapshot> {
    yardmaster_core::snapshot().context("could not read listening sockets")
}

fn list(json: bool, all: bool, udp: bool) -> anyhow::Result<()> {
    let mut snapshot = take_snapshot()?;
    let config = Config::load()?;
    snapshot.entries.retain(|e| {
        (udp || e.protocol == Protocol::Tcp)
            && (all
                || (!e.classification.hidden_by_default && !config.is_hidden(e.protocol, e.port)))
    });

    if json {
        println!("{}", serde_json::to_string_pretty(&snapshot)?);
    } else if snapshot.entries.is_empty() {
        println!(
            "No listening ports{}.",
            if all { "" } else { " (try --all)" }
        );
    } else {
        println!("{}", render_table(&snapshot, &config));
    }
    if !json {
        for note in &snapshot.notes {
            eprintln!("note: {note}");
        }
    }
    Ok(())
}

/// Orphans worth cleaning: a deleted cwd or an ended agent session. `LauncherGone` is a
/// weak hint and is never acted on automatically.
fn is_cleanable(entry: &PortEntry, extra_protected: &[String]) -> bool {
    matches!(
        entry.orphan,
        Some(OrphanReason::CwdDeleted | OrphanReason::AgentSessionEnded)
    ) && !entry.classification.protected_by_default
        && yardmaster_core::kill::protected_match(entry, extra_protected).is_none()
        && entry.same_user
}

fn clean(json: bool, yes: bool, force: bool, grace: u64) -> anyhow::Result<()> {
    let snapshot = take_snapshot()?;
    let config = Config::load()?;
    let targets: Vec<&PortEntry> = snapshot
        .entries
        .iter()
        .filter(|e| is_cleanable(e, &config.protected))
        .collect();

    if !yes {
        if json {
            println!("{}", serde_json::to_string_pretty(&targets)?);
        } else if targets.is_empty() {
            println!("No orphaned dev servers.");
        } else {
            let dry = Snapshot {
                taken_at_ms: snapshot.taken_at_ms,
                entries: targets.iter().map(|e| (*e).clone()).collect(),
                notes: Vec::new(),
            };
            println!("{}", render_table(&dry, &config));
            println!(
                "{} orphaned dev server{} would be stopped; re-run with --yes to do it.",
                targets.len(),
                if targets.len() == 1 { "" } else { "s" }
            );
        }
        return Ok(());
    }

    let options = KillOptions {
        grace: Duration::from_secs(grace),
        force_after_grace: force,
        kill_tree: true,
        allow_protected: false,
        protected: config.protected,
    };
    let mut reports = Vec::new();
    let mut failed = false;
    for entry in targets {
        let report = kill_safely(entry, &options)?;
        if !matches!(
            report.outcome,
            KillOutcome::Terminated | KillOutcome::Forced | KillOutcome::AlreadyGone
        ) {
            failed = true;
        }
        if !json {
            println!("{}", summarize_kill(&report, false));
        }
        reports.push(report);
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&reports)?);
    } else if reports.is_empty() {
        println!("No orphaned dev servers.");
    }
    if failed {
        std::process::exit(1);
    }
    Ok(())
}

fn whois(json: bool, port: u16) -> anyhow::Result<()> {
    let mut discovery = Discovery::new();
    let snapshot = discovery
        .snapshot()
        .context("could not read listening sockets")?;
    // The caller: the agent session this command runs in (if any) and its folder.
    let me = discovery.self_owner();
    let cwd = std::env::current_dir().ok();
    let config = Config::load()?;
    let verdict = yardmaster_core::verdict::verdict(
        &snapshot,
        port,
        &VerdictContext {
            me: me.as_ref(),
            cwd: cwd.as_deref(),
            extra_protected: &config.protected,
        },
    );
    let Some(entry) = snapshot.tcp(port) else {
        // Nothing visible: probe the port so "free" and "owned by someone you cannot
        // see" (other user, Windows reserved range) are told apart.
        let probe = free_port::probe(port);
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "port": port,
                    "listening": false,
                    "probe": probe,
                    "verdict": verdict,
                }))?
            );
            return Ok(());
        }
        match probe {
            yardmaster_core::PortProbe::Free => {
                println!("nothing is listening on tcp/{port}; the port is free");
                print!("{}", describe_verdict(&verdict));
                return Ok(());
            }
            yardmaster_core::PortProbe::Bound { error, hint } => {
                print!("{}", describe_verdict(&verdict));
                bail!("no visible listener on tcp/{port}, but binding it failed ({error}): {hint}");
            }
        }
    };
    if json {
        let mut value = serde_json::to_value(entry)?;
        if let Some(map) = value.as_object_mut() {
            map.insert("verdict".into(), serde_json::to_value(&verdict)?);
        }
        println!("{}", serde_json::to_string_pretty(&value)?);
    } else {
        print!(
            "{}{}{}",
            describe(entry),
            describe_kept(&config, entry),
            describe_verdict(&verdict)
        );
    }
    Ok(())
}

/// The label, pin, and hidden flag the user keeps for this port (empty when none).
fn describe_kept(config: &Config, entry: &PortEntry) -> String {
    let mut out = String::new();
    if let Some(label) = config.label(entry.protocol, entry.port) {
        let _ = writeln!(
            out,
            "label     {}",
            yardmaster_core::redact::strip_control(label)
        );
    }
    let mut flags = Vec::new();
    if config.is_pinned(entry.protocol, entry.port) {
        flags.push("pinned");
    }
    if config.is_hidden(entry.protocol, entry.port) {
        flags.push("hidden");
    }
    if !flags.is_empty() {
        let _ = writeln!(out, "kept      {}", flags.join(", "));
    }
    out
}

/// The "Verdict:" block `whois` prints: who holds the port, what to do, and why.
fn describe_verdict(verdict: &Verdict) -> String {
    let mut out = format!(
        "\nVerdict:\n  kind         {}\n  action       {}\n  message      {}\n",
        verdict.kind.as_str(),
        verdict.action.as_str(),
        verdict.message
    );
    if let Some(alternative) = verdict.alternative {
        let _ = writeln!(out, "  alternative  {alternative}");
    }
    out
}

fn kill(json: bool, port: u16, options: &KillOptions) -> anyhow::Result<()> {
    let snapshot = take_snapshot()?;
    let Some(entry) = snapshot.tcp(port) else {
        bail!("nothing is listening on tcp/{port}");
    };
    let report = kill_safely(entry, options)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("{}", summarize_kill(&report, true));
    }
    let ok = matches!(
        report.outcome,
        KillOutcome::Terminated | KillOutcome::Forced | KillOutcome::AlreadyGone
    );
    if ok {
        Ok(())
    } else {
        std::process::exit(1)
    }
}

fn summarize_kill(report: &yardmaster_core::KillReport, suggest_allow_protected: bool) -> String {
    let target = format!(
        "{} (pid {}) on tcp/{}",
        report.process_name, report.pid, report.port
    );
    let mut out = match &report.outcome {
        KillOutcome::AlreadyGone => format!("{target}: already gone"),
        KillOutcome::Terminated => {
            format!("{target}: stopped gracefully in {} ms", report.elapsed_ms)
        }
        KillOutcome::Forced => format!(
            "{target}: needed a forceful kill ({} ms)",
            report.elapsed_ms
        ),
        KillOutcome::StillRunning => {
            format!(
                "{target}: still running after {} ms (re-run with --force to escalate)",
                report.elapsed_ms
            )
        }
        KillOutcome::PermissionDenied => format!("{target}: permission denied"),
        KillOutcome::Refused { reason } => {
            format!(
                "{target}: refused ({})",
                describe_refusal(reason, suggest_allow_protected)
            )
        }
    };
    let survivors: Vec<String> = report
        .children
        .iter()
        .filter(|c| {
            matches!(
                c.outcome,
                KillOutcome::StillRunning | KillOutcome::PermissionDenied
            )
        })
        .map(|c| format!("{} ({})", c.name, c.pid))
        .collect();
    if !survivors.is_empty() {
        let _ = write!(out, "\n  children still running: {}", survivors.join(", "));
    }
    if let Some(hint) = &report.supervisor_hint {
        let _ = write!(out, "\n  note: {hint}");
    }
    if !report.port_free && !matches!(report.outcome, KillOutcome::Refused { .. }) {
        out.push_str("\n  port is still in use");
    }
    out
}

fn describe_refusal(
    reason: &yardmaster_core::RefuseReason,
    suggest_allow_protected: bool,
) -> String {
    match reason {
        yardmaster_core::RefuseReason::Protected { .. } if suggest_allow_protected => {
            format!("{}; pass --allow-protected", reason.describe())
        }
        _ => reason.describe(),
    }
}

fn describe(entry: &PortEntry) -> String {
    let mut lines = vec![
        format!(
            "port      tcp/{} ({})",
            entry.port,
            scope_label(entry.scope)
        ),
        format!(
            "process   {} (pid {}{})",
            entry.process_name,
            entry.pid,
            entry
                .parent_pid
                .map(|p| format!(", parent {p}"))
                .unwrap_or_default()
        ),
    ];
    if !entry.cmdline.is_empty() {
        lines.push(format!("command   {}", entry.cmdline.join(" ")));
    }
    if let Some(cwd) = &entry.cwd {
        let missing = if entry.cwd_exists { "" } else { "  (deleted)" };
        lines.push(format!("cwd       {}{missing}", cwd.display()));
    }
    if let Some(project) = &entry.project {
        lines.push(format!(
            "project   {} [{}]",
            project.name,
            kind_label(project.kind)
        ));
        if let Some(framework) = &project.framework {
            lines.push(format!("framework {}", framework.display()));
        }
        if let Some(git) = &project.git {
            let branch = git
                .branch()
                .map_or_else(|| "detached".to_owned(), str::to_owned);
            let worktree = git
                .worktree
                .as_ref()
                .map(|w| {
                    format!(
                        " (worktree {}{})",
                        w.name,
                        if w.agent_managed {
                            ", agent-managed"
                        } else {
                            ""
                        }
                    )
                })
                .unwrap_or_default();
            lines.push(format!("git       {branch}{worktree}"));
        }
    }
    if let Some(agent) = &entry.agent {
        lines.push(format!("agent     {}", agent_label(agent)));
    }
    if let Some(orphan) = &entry.orphan {
        lines.push(format!("orphan    {}", orphan.label()));
    }
    lines.push(format!(
        "resources {} RAM, {:.1}% CPU{}",
        human_bytes(entry.memory_bytes),
        entry.cpu_percent,
        entry
            .started_at
            .map(|s| format!(", up {}", human_uptime(s)))
            .unwrap_or_default()
    ));
    lines.push(format!(
        "category  {:?}{}{}",
        entry.classification.category,
        if entry.classification.protected_by_default {
            ", protected"
        } else {
            ""
        },
        if entry.classification.hidden_by_default {
            ", hidden by default"
        } else {
            ""
        }
    ));
    lines.join("\n") + "\n"
}

fn render_table(snapshot: &Snapshot, config: &Config) -> Table {
    let mut table = ui::table();
    table.set_header([
        "PORT",
        "PID",
        "PROCESS",
        "PROJECT",
        "FRAMEWORK",
        "BRANCH",
        "AGENT",
        "MEM",
        "SCOPE",
    ]);
    for entry in &snapshot.entries {
        table.add_row(row(entry, config));
    }
    table
}

fn row(entry: &PortEntry, config: &Config) -> Vec<Cell> {
    let project = entry.project.as_ref();
    let label = config.label(entry.protocol, entry.port);
    let mut process = entry.process_name.clone();
    if let Some(orphan) = &entry.orphan {
        let _ = write!(process, " ⚠ {}", orphan.label());
    }
    vec![
        Cell::new(entry.port),
        Cell::new(entry.pid),
        Cell::new(process),
        Cell::new(
            label
                .or_else(|| project.map(|p| p.name.as_str()))
                .unwrap_or_default(),
        ),
        Cell::new(
            project
                .and_then(|p| p.framework.as_ref())
                .map(yardmaster_core::FrameworkTag::display)
                .unwrap_or_default(),
        ),
        Cell::new(
            project
                .and_then(|p| p.git.as_ref())
                .and_then(|g| g.branch())
                .unwrap_or_default(),
        ),
        Cell::new(entry.agent.as_ref().map(agent_label).unwrap_or_default()),
        Cell::new(human_bytes(entry.memory_bytes)),
        Cell::new(scope_label(entry.scope)),
    ]
}

fn scope_label(scope: BindScope) -> &'static str {
    match scope {
        BindScope::Loopback => "local",
        BindScope::Network => "LAN",
    }
}

fn kind_label(kind: yardmaster_core::ProjectKind) -> &'static str {
    use yardmaster_core::ProjectKind as K;
    match kind {
        K::Node => "node",
        K::Rust => "rust",
        K::Go => "go",
        K::Python => "python",
        K::Ruby => "ruby",
        K::Php => "php",
        K::DotNet => "dotnet",
        K::Java => "java",
        K::Elixir => "elixir",
        K::Unknown => "unknown",
    }
}

fn agent_label(agent: &yardmaster_core::AgentOwner) -> String {
    let mut label = agent.agent.label();
    if agent.confidence == Confidence::EditorTerminal {
        label.push_str(" terminal");
    }
    if let Some(id) = &agent.session_id {
        let _ = write!(label, " #{id}");
    }
    if agent.session_alive == Some(false) {
        label.push_str(" (session ended)");
    }
    label
}

#[allow(clippy::cast_precision_loss)] // display only
fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn human_uptime(started_at: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let secs = now.saturating_sub(started_at);
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h {}m", s / 3600, (s % 3600) / 60),
        s => format!("{}d {}h", s / 86_400, (s % 86_400) / 3600),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        free_port_command, grouped_help, human_bytes, human_count, human_uptime, is_cleanable,
        live_session_row, summarize_kill, truncate, Cli, CliAgent, HELP_GROUPS,
    };
    use clap::{CommandFactory, ValueEnum};

    #[test]
    fn every_command_is_in_exactly_one_help_group() {
        let command = Cli::command();
        for sub in command.get_subcommands() {
            let name = sub.get_name();
            let n = HELP_GROUPS
                .iter()
                .flat_map(|(_, names)| names.iter())
                .filter(|g| **g == name)
                .count();
            assert_eq!(n, 1, "{name} is in {n} help groups");
        }
        for (_, names) in HELP_GROUPS {
            for name in *names {
                assert!(
                    command.find_subcommand(name).is_some(),
                    "{name} is no command"
                );
            }
        }
        let text = grouped_help(&command);
        assert!(text.contains("Ports:") && text.contains("  kill"), "{text}");
    }

    #[test]
    fn the_command_line_definition_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn agent_filter_spellings() {
        for (name, agent) in [
            ("cursor", yardmaster_core::Agent::Cursor),
            ("antigravity", yardmaster_core::Agent::Antigravity),
            ("pi", yardmaster_core::Agent::Pi),
            ("qwen", yardmaster_core::Agent::QwenCode),
            ("qwen-code", yardmaster_core::Agent::QwenCode),
            ("kimi", yardmaster_core::Agent::KimiCode),
            ("kimi-code", yardmaster_core::Agent::KimiCode),
        ] {
            let f = CliAgent::from_str(name, false).unwrap();
            assert!(f.matches(&agent), "{name}");
            assert_eq!(f.agent(), agent);
        }
    }

    #[test]
    fn cleanable_respects_user_protected_and_refusal_hints_only_apply_to_kill() {
        let mut entry = yardmaster_core::PortEntry {
            port: 3000,
            protocol: yardmaster_core::Protocol::Tcp,
            bind_addrs: Vec::new(),
            scope: yardmaster_core::BindScope::Loopback,
            pid: 42,
            parent_pid: None,
            process_name: "my-daemon".into(),
            exe: None,
            cmdline: Vec::new(),
            cwd: None,
            cwd_exists: true,
            started_at: None,
            cpu_percent: 0.0,
            memory_bytes: 0,
            user: None,
            same_user: true,
            project: None,
            agent: None,
            orphan: Some(yardmaster_core::OrphanReason::AgentSessionEnded),
            classification: yardmaster_core::Classification {
                category: yardmaster_core::Category::Dev,
                hidden_by_default: false,
                helper_port: false,
                protected_by_default: false,
            },
        };
        assert!(is_cleanable(&entry, &[]));
        assert!(!is_cleanable(&entry, &["my-daemon".into()]));
        entry.orphan = Some(yardmaster_core::OrphanReason::LauncherGone);
        assert!(!is_cleanable(&entry, &[]));

        let report = yardmaster_core::KillReport {
            port: 3000,
            protocol: yardmaster_core::Protocol::Tcp,
            pid: 42,
            process_name: "postgres".into(),
            outcome: yardmaster_core::KillOutcome::Refused {
                reason: yardmaster_core::RefuseReason::Protected {
                    matched: "postgres".into(),
                },
            },
            children: Vec::new(),
            port_free: false,
            supervisor_hint: None,
            elapsed_ms: 0,
        };
        assert!(summarize_kill(&report, true).contains("--allow-protected"));
        assert!(!summarize_kill(&report, false).contains("--allow-protected"));

        assert!(free_port_command(false, 0, 100, false, None).is_err());
    }

    #[test]
    fn formats_counts_and_truncates() {
        assert_eq!(human_count(999), "999");
        assert_eq!(human_count(12_345), "12.3k");
        assert_eq!(human_count(4_200_000), "4.2M");
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("çğü", 3), "çğü");
    }

    #[test]
    fn formats_bytes() {
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(1536), "1.5 KB");
        assert_eq!(human_bytes(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn formats_uptime_relative_to_now() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        assert_eq!(human_uptime(now - 5), "5s");
        assert_eq!(human_uptime(now - 3 * 3600 - 120), "3h 2m");
    }

    fn live_session(session_id: Option<&str>) -> yardmaster_agents::LiveSession {
        yardmaster_agents::LiveSession {
            agent: yardmaster_core::Agent::ClaudeCode,
            pid: 48211,
            session_id: session_id.map(str::to_owned),
            title: Some("Fix the cart totals".into()),
            cwd: Some("/work/storefront".into()),
            status: yardmaster_agents::LiveStatus::Working,
            status_since_ms: None,
            started_at_ms: None,
            entrypoint: None,
            transcript: None,
            process: yardmaster_core::ProcessTarget::default(),
            detached: Vec::new(),
            footprint: yardmaster_agents::Footprint::default(),
            terminal: None,
            worktree: None,
        }
    }

    #[test]
    fn now_rows_show_the_start_of_the_session_id() {
        let row = live_session_row(&live_session(Some("a1b2c3d4-5e6f-7a8b-9c0d-1e2f3a4b5c6d")));
        assert_eq!(row[1], "48211");
        assert_eq!(row[2], "a1b2c3d4");
        assert_eq!(row[3], "storefront");
    }

    #[test]
    fn now_rows_leave_the_id_empty_when_it_is_unknown() {
        let row = live_session_row(&live_session(None));
        assert_eq!(row[1], "48211");
        assert_eq!(row[2], "");
        assert_eq!(row.len(), 11);
    }
}
