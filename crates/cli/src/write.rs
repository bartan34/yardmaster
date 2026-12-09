//! `yardmaster mcp copy`, `yardmaster skills link`, and `yardmaster skills unlink`: the CLI
//! side of Write. Every change to what an agent loads happens in `yardmaster_agents::write`
//! (through each vendor's own `mcp add` command, or as symbolic links into
//! `~/.agents/skills`); this module picks, prints the dry run, and asks for `--yes`.

use std::path::{Path, PathBuf};

use anyhow::bail;
use clap::Subcommand;
use comfy_table::{Cell, Table};
use yardmaster_agents::config::{McpServer, Scope, Transport};
use yardmaster_agents::write::{
    apply_mcp_copy, apply_skill_links, plan_mcp_copy, plan_skill_links, plan_skill_unlinks,
    Applied, McpCopyPlan, McpPick, Outcome, PlanKind, Planned, SkillLinkPlan, WriteReport,
};
use yardmaster_agents::ConfigRoots;
use yardmaster_core::redact::redact_text;
use yardmaster_core::Agent;

use super::config::tilde;
use super::ui::{self, Tone};
use super::{plural, CliAgent};

pub(crate) fn agents(list: &[CliAgent]) -> Vec<Agent> {
    list.iter().copied().map(CliAgent::agent).collect()
}

#[derive(Subcommand)]
pub(crate) enum McpAction {
    /// Add an MCP server one agent has to the other agents, through each agent's own
    /// `mcp add` command (dry run unless --yes). Servers with environment values,
    /// headers, or credentials are refused
    Copy {
        /// The server's name, as `yardmaster config --what mcp` shows it
        name: String,
        /// Copy this agent's entry when agents use the name for different servers
        #[arg(long, value_enum)]
        from: Option<CliAgent>,
        /// Add it to these agents (comma-separated; default: every installed agent
        /// that does not have it)
        #[arg(long, value_enum, value_delimiter = ',')]
        to: Vec<CliAgent>,
        /// Actually make the changes; without this flag only a dry run is printed
        #[arg(long)]
        yes: bool,
    },
    /// Start the configured MCP servers and see whether they answer, and with which tools
    ///
    /// Starts each stdio server the way its agent would (remote servers get one request)
    /// and asks for its tools. Only the agents' configuration is read; nothing is
    /// written. Every check ends within 10 seconds. Exits 2 when a server failed or
    /// timed out; a server that needs a sign-in is not a failure.
    Check {
        /// The server's name, as `yardmaster config --what mcp` shows it (every entry
        /// with that name is checked, even a disabled one)
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        name: Option<String>,
        /// Check every enabled server
        #[arg(long)]
        all: bool,
        /// Only this agent's entries
        #[arg(long, value_enum)]
        agent: Option<CliAgent>,
    },
    /// Connect Yardmaster's own MCP server to your agents (dry run unless --yes)
    ///
    /// Adds `yardmaster-mcp` to each installed agent through the agent's own `mcp add`
    /// command, so agents can list ports, stop a server safely, and check secrets,
    /// rules, skills, and limits. Agents without an add command are listed with where
    /// to add it by hand.
    Connect {
        /// Only these agents (comma-separated; default: every installed agent that is
        /// not connected)
        #[arg(long, value_enum, value_delimiter = ',')]
        to: Vec<CliAgent>,
        /// The server binary agents should start: `yardmaster-mcp`, or the Yardmaster
        /// app binary (started with --mcp). Default: yardmaster-mcp on PATH
        #[arg(long)]
        program: Option<PathBuf>,
        /// Actually make the changes; without this flag only a dry run is printed
        #[arg(long)]
        yes: bool,
    },
    /// Remove Yardmaster's own MCP server from your agents (dry run unless --yes)
    ///
    /// Runs each agent's own `mcp remove`, and only for entries that start Yardmaster;
    /// no other server is ever removed.
    Disconnect {
        /// Only these agents (comma-separated; default: every agent that has it)
        #[arg(long, value_enum, value_delimiter = ',')]
        from: Vec<CliAgent>,
        /// Actually make the changes; without this flag only a dry run is printed
        #[arg(long)]
        yes: bool,
    },
    /// Which agents start Yardmaster's MCP server, and from where
    Status,
    /// List the tools Yardmaster's MCP server offers, and turn them on or off
    ///
    /// A tool turned off is not offered to agents; the change applies the next time an
    /// agent starts the server.
    Tools {
        /// Turn these tools on (comma-separated)
        #[arg(long, value_delimiter = ',')]
        enable: Vec<String>,
        /// Turn these tools off (comma-separated)
        #[arg(long, value_delimiter = ',')]
        disable: Vec<String>,
    },
}

#[derive(Subcommand)]
pub(crate) enum SkillsAction {
    /// Install a skill from GitHub into ~/.agents/skills (dry run unless --yes)
    ///
    /// The source is `owner/repo`, `owner/repo/path`, either with `@ref`, or a
    /// github.com URL. The dry run shows the commit, every file, and the SKILL.md text.
    /// Nothing from the skill is run, and an existing skill is never replaced. Share the
    /// installed skill with the agents using `skills link`.
    Add {
        /// Where the skill is: owner/repo, owner/repo/path/to/skill, owner/repo@ref, or
        /// a https://github.com/… address
        spec: String,
        /// Actually install it; without this flag only a dry run is printed
        #[arg(long)]
        yes: bool,
    },
    /// Find skill repositories on GitHub (one request, sent only when you run this)
    ///
    /// Searches repository names, descriptions, and topics through GitHub's public
    /// search, without signing in (10 searches a minute). Prints the best matches;
    /// nothing is installed. `skills add` previews one.
    Search {
        /// What to look for (at least 2 characters)
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Show one installed skill: its description, where each agent loads it from, and
    /// the start of its SKILL.md
    Show {
        /// The skill (folder name, as `yardmaster config --what skills` shows it)
        name: String,
    },
    /// Check which installed skills have a newer version at their GitHub source
    ///
    /// Works for skills installed with `skills add` or `npx skills add` (their source
    /// is recorded). Fetches each repository once, folder listings only.
    Check {
        /// The skills to check (default: every skill with a recorded source)
        names: Vec<String>,
    },
    /// Update an installed skill from its GitHub source (dry run unless --yes)
    ///
    /// The dry run lists files added, changed, and removed and the SKILL.md diff. The
    /// installed version is moved to Yardmaster's skill backups, never deleted.
    Update {
        /// The skill (folder name in ~/.agents/skills)
        name: String,
        /// Actually update it; without this flag only a dry run is printed
        #[arg(long)]
        yes: bool,
    },
    /// Share skills from ~/.agents/skills with the agents as symbolic links (dry run
    /// unless --yes). A folder that is already there is never replaced
    Link {
        /// The skills to link (folder names in ~/.agents/skills)
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        names: Vec<String>,
        /// Every skill in ~/.agents/skills
        #[arg(long)]
        all: bool,
        /// Link into these agents (comma-separated; default: every agent that already
        /// has a skills folder)
        #[arg(long, value_enum, value_delimiter = ',')]
        to: Vec<CliAgent>,
        /// Actually make the links; without this flag only a dry run is printed
        #[arg(long)]
        yes: bool,
    },
    /// Remove the links that share ~/.agents/skills with the agents (dry run unless
    /// --yes). Only links into ~/.agents/skills are removed, never a folder
    Unlink {
        /// The skills to unlink (folder names)
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        names: Vec<String>,
        /// Every skill in ~/.agents/skills
        #[arg(long)]
        all: bool,
        /// Remove the links from these agents (comma-separated; default: every agent
        /// that has a skills folder)
        #[arg(long, value_enum, value_delimiter = ',')]
        from: Vec<CliAgent>,
        /// Actually remove the links; without this flag only a dry run is printed
        #[arg(long)]
        yes: bool,
    },
}

/// What a write step is called in the ACTION column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verb {
    Run,
    Link,
    Unlink,
    Add,
    Edit,
    Fix,
}

impl Verb {
    fn word(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Link => "link",
            Self::Unlink => "unlink",
            Self::Add => "add",
            Self::Edit => "edit",
            Self::Fix => "fix",
        }
    }
}

/// A dry run that can be applied: both plans of the library, seen the same way.
pub(crate) trait Plan {
    fn steps(&self) -> &[Planned];
    fn writes(&self) -> usize;
    fn apply(&self) -> WriteReport;
    fn to_json(&self) -> serde_json::Result<String>;
}

impl Plan for McpCopyPlan {
    fn steps(&self) -> &[Planned] {
        McpCopyPlan::steps(self)
    }
    fn writes(&self) -> usize {
        McpCopyPlan::writes(self)
    }
    fn apply(&self) -> WriteReport {
        apply_mcp_copy(self)
    }
    fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }
}

impl Plan for SkillLinkPlan {
    fn steps(&self) -> &[Planned] {
        SkillLinkPlan::steps(self)
    }
    fn writes(&self) -> usize {
        SkillLinkPlan::writes(self)
    }
    fn apply(&self) -> WriteReport {
        apply_skill_links(self)
    }
    fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }
}

pub(crate) fn run_mcp(json: bool, action: McpAction) -> anyhow::Result<()> {
    match action {
        McpAction::Copy {
            name,
            from,
            to,
            yes,
        } => mcp_copy(json, &name, from, &to, yes),
        McpAction::Check { name, all, agent } => {
            super::check::run(json, name.as_deref(), all, agent)
        }
        McpAction::Connect { to, program, yes } => super::selfmcp::connect(json, &to, program, yes),
        McpAction::Disconnect { from, yes } => super::selfmcp::disconnect(json, &from, yes),
        McpAction::Status => super::selfmcp::status(json),
        McpAction::Tools { enable, disable } => super::selfmcp::tools(json, &enable, &disable),
    }
}

pub(crate) fn run_skills(json: bool, action: SkillsAction) -> anyhow::Result<()> {
    match action {
        SkillsAction::Add { spec, yes } => super::install::run(json, &spec, yes),
        SkillsAction::Search { text } => super::skills::search(json, &text),
        SkillsAction::Show { name } => super::skills::show(json, &name),
        SkillsAction::Check { names } => super::install::check(json, &names),
        SkillsAction::Update { name, yes } => super::install::update(json, &name, yes),
        SkillsAction::Link {
            names,
            all,
            to,
            yes,
        } => skills_link(json, &pick_names(all, names), &to, yes),
        SkillsAction::Unlink {
            names,
            all,
            from,
            yes,
        } => skills_unlink(json, &pick_names(all, names), &from, yes),
    }
}

pub(crate) fn roots() -> anyhow::Result<ConfigRoots> {
    let Some(roots) = ConfigRoots::detect() else {
        bail!("no home directory known");
    };
    Ok(roots)
}

fn mcp_copy(
    json: bool,
    name: &str,
    from: Option<CliAgent>,
    to: &[CliAgent],
    yes: bool,
) -> anyhow::Result<()> {
    let roots = roots()?;
    let scan = yardmaster_agents::scan_all();
    let hints = hints(
        scan.sessions.iter().filter_map(|s| s.cwd.clone()),
        std::env::current_dir().ok(),
    );
    let pick = McpPick {
        name: name.to_owned(),
        agent: from.map(CliAgent::agent),
    };
    let plan = plan_mcp_copy(&roots, &hints, &pick, &agents(to))?;
    let header = mcp_header(plan.source(), Some(&roots.home));
    execute(json, yes, &plan, &header, Verb::Run)
}

fn skills_link(json: bool, names: &[String], to: &[CliAgent], yes: bool) -> anyhow::Result<()> {
    let plan = plan_skill_links(&roots()?, names, &agents(to))?;
    let header = skills_header(Verb::Link, plan.steps());
    execute(json, yes, &plan, &header, Verb::Link)
}

fn skills_unlink(json: bool, names: &[String], from: &[CliAgent], yes: bool) -> anyhow::Result<()> {
    let plan = plan_skill_unlinks(&roots()?, names, &agents(from))?;
    let header = skills_header(Verb::Unlink, plan.steps());
    execute(json, yes, &plan, &header, Verb::Unlink)
}

/// The dry run, or (with `yes` and something to write) the apply. Exits 1 when a step
/// failed.
pub(crate) fn execute<P: Plan>(
    json: bool,
    yes: bool,
    plan: &P,
    header: &str,
    verb: Verb,
) -> anyhow::Result<()> {
    if !(yes && plan.writes() > 0) {
        if json {
            println!("{}", plan.to_json()?);
        } else {
            println!("{header}");
            if !plan.steps().is_empty() {
                println!("{}", plan_table(plan.steps(), verb));
            }
            println!("{}", plan_footer(plan.writes()));
        }
        return Ok(());
    }
    let report = plan.apply();
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("{header}");
        println!("{}", report_table(&report.results));
        println!("{}", report_summary(&report));
    }
    if report.failed() > 0 {
        std::process::exit(1);
    }
    Ok(())
}

/// The skills to work on: none named (the library reads that as every skill) when
/// `--all` is given. Clap already rejects names together with `--all`.
fn pick_names(all: bool, names: Vec<String>) -> Vec<String> {
    if all {
        Vec::new()
    } else {
        names
    }
}

/// Project folders whose files the plan should read: where sessions ran, then the
/// current folder; each once.
pub(crate) fn hints(
    session_dirs: impl IntoIterator<Item = PathBuf>,
    current: Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in session_dirs.into_iter().chain(current) {
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

/// `Copy figma (http https://… from Claude Code, user)`: what is copied and where it
/// is copied from. Masked like any text that leaves the scanner.
fn mcp_header(server: &McpServer, home: Option<&Path>) -> String {
    let how = match &server.transport {
        Transport::Stdio { .. } => format!("stdio {}", server.transport.label()),
        Transport::Http { .. } => format!("http {}", server.transport.label()),
        Transport::Sse { .. } => format!("sse {}", server.transport.label()),
        Transport::Unknown => "no command or URL".to_owned(),
    };
    redact_text(&format!(
        "Copy {} ({how} from {}, {})",
        server.name,
        server.agent.label(),
        scope_text(server, home)
    ))
}

fn scope_text(server: &McpServer, home: Option<&Path>) -> String {
    match (server.scope, server.project.as_deref()) {
        (Scope::User, _) | (_, None) => server.scope.label().to_owned(),
        (scope, Some(project)) => format!("{} {}", scope.label(), tilde(project, home)),
    }
}

/// `Link 3 skills from ~/.agents/skills`, counting each skill once however many agents
/// it goes to.
fn skills_header(verb: Verb, steps: &[Planned]) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for step in steps {
        if !seen.contains(&step.item.as_str()) {
            seen.push(&step.item);
        }
    }
    if seen.is_empty() {
        return format!(
            "No skills to {}: nothing in ~/.agents/skills, or no agent with a skills folder.",
            verb.word()
        );
    }
    let skills = plural(seen.len(), "skill", "skills");
    match verb {
        Verb::Unlink => format!("Unlink {skills} (links into ~/.agents/skills)"),
        Verb::Run | Verb::Link | Verb::Add | Verb::Edit | Verb::Fix => {
            format!("Link {skills} from ~/.agents/skills")
        }
    }
}

fn plan_word(kind: PlanKind, verb: Verb) -> &'static str {
    match kind {
        PlanKind::Write => verb.word(),
        PlanKind::Skip => "skip",
        PlanKind::Refuse => "refused",
    }
}

fn outcome_word(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Done => "done",
        Outcome::Skipped => "skipped",
        Outcome::Refused => "refused",
        Outcome::Failed => "failed",
    }
}

pub(crate) fn grid<const N: usize>(header: [&str; N]) -> Table {
    let mut table = ui::table();
    table.set_header(header);
    table
}

/// One row per planned step. The detail (the exact command or link, or the reason) is
/// never shortened.
pub(crate) fn plan_table(steps: &[Planned], verb: Verb) -> Table {
    let mut table = grid(["AGENT", "ITEM", "ACTION", "DETAIL"]);
    for step in steps {
        let tone = match step.kind {
            PlanKind::Refuse => Some(Tone::Warn),
            PlanKind::Write | PlanKind::Skip => None,
        };
        table.add_row([
            Cell::new(step.agent.label()),
            Cell::new(&step.item),
            ui::cell(plan_word(step.kind, verb), tone),
            Cell::new(&step.detail),
        ]);
    }
    table
}

/// One row per applied step.
pub(crate) fn report_table(results: &[Applied]) -> Table {
    let mut table = grid(["AGENT", "ITEM", "RESULT", "DETAIL"]);
    for result in results {
        let tone = match result.outcome {
            Outcome::Failed => Some(Tone::Bad),
            Outcome::Refused => Some(Tone::Warn),
            Outcome::Done | Outcome::Skipped => None,
        };
        table.add_row([
            Cell::new(result.agent.label()),
            Cell::new(&result.item),
            ui::cell(outcome_word(result.outcome), tone),
            Cell::new(&result.detail),
        ]);
    }
    table
}

pub(crate) fn plan_footer(writes: usize) -> String {
    if writes == 0 {
        "Nothing to do.".to_owned()
    } else {
        format!(
            "{} to make. Run again with --yes to apply.",
            plural(writes, "change", "changes")
        )
    }
}

/// A one-step apply that did not end in `done`: refused by the re-check or failed.
/// (`skipped` is fine: it was already the way it should be.)
pub(crate) fn not_applied(report: &WriteReport) -> bool {
    report
        .results
        .iter()
        .any(|r| matches!(r.outcome, Outcome::Failed | Outcome::Refused))
}

pub(crate) fn report_summary(report: &WriteReport) -> String {
    format!("{} done, {} failed.", report.done(), report.failed())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Skills {
        #[command(subcommand)]
        action: SkillsAction,
    }

    #[derive(Parser)]
    struct Mcp {
        #[command(subcommand)]
        action: McpAction,
    }

    fn planned(agent: Agent, item: &str, kind: PlanKind, detail: &str) -> Planned {
        Planned {
            agent,
            item: item.to_owned(),
            kind,
            detail: detail.to_owned(),
        }
    }

    fn applied(agent: Agent, item: &str, outcome: Outcome, detail: &str) -> Applied {
        Applied {
            agent,
            item: item.to_owned(),
            outcome,
            detail: detail.to_owned(),
        }
    }

    fn text(mut table: Table) -> String {
        table.force_no_tty();
        table.to_string()
    }

    fn server(transport: Transport, scope: Scope, project: Option<&str>) -> McpServer {
        McpServer {
            agent: Agent::ClaudeCode,
            name: "figma".to_owned(),
            scope,
            project: project.map(PathBuf::from),
            source: PathBuf::from("/home/me/.claude.json"),
            transport,
            enabled: true,
            env_keys: Vec::new(),
            has_secrets: false,
            identity: String::new(),
        }
    }

    #[test]
    fn write_agents_map_to_the_agents_they_name() {
        assert_eq!(CliAgent::Claude.agent(), Agent::ClaudeCode);
        assert_eq!(CliAgent::Codex.agent(), Agent::Codex);
        assert_eq!(CliAgent::Opencode.agent(), Agent::OpenCode);
        assert_eq!(CliAgent::Cursor.agent(), Agent::Cursor);
        assert_eq!(CliAgent::Gemini.agent(), Agent::GeminiCli);
        assert_eq!(CliAgent::Qwen.agent(), Agent::QwenCode);
        assert_eq!(CliAgent::Pi.agent(), Agent::Pi);
        assert_eq!(CliAgent::Kimi.agent(), Agent::KimiCode);
        assert_eq!(CliAgent::Antigravity.agent(), Agent::Antigravity);
        assert_eq!(
            agents(&[CliAgent::Gemini, CliAgent::Claude]),
            vec![Agent::GeminiCli, Agent::ClaudeCode]
        );
        let left = agents(&[]);
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn agent_values_are_the_lowercase_names() {
        let parsed = Mcp::try_parse_from([
            "t",
            "copy",
            "figma",
            "--from",
            "claude",
            "--to",
            "codex,opencode,cursor,gemini",
        ])
        .expect("parses");
        let McpAction::Copy {
            name,
            from,
            to,
            yes,
        } = parsed.action
        else {
            panic!("expected copy");
        };
        assert_eq!(name, "figma");
        assert_eq!(from, Some(CliAgent::Claude));
        assert_eq!(
            to,
            vec![
                CliAgent::Codex,
                CliAgent::Opencode,
                CliAgent::Cursor,
                CliAgent::Gemini
            ]
        );
        assert!(!yes);
        assert!(Mcp::try_parse_from(["t", "copy", "figma", "--to", "windsurf"]).is_err());
        assert!(Mcp::try_parse_from(["t", "copy"]).is_err());
    }

    #[test]
    fn skills_need_names_or_all_but_not_both() {
        assert!(Skills::try_parse_from(["t", "link"]).is_err());
        assert!(Skills::try_parse_from(["t", "unlink"]).is_err());
        assert!(Skills::try_parse_from(["t", "link", "a", "--all"]).is_err());
        assert!(Skills::try_parse_from(["t", "unlink", "a", "--all"]).is_err());

        let all =
            Skills::try_parse_from(["t", "link", "--all", "--to", "claude,codex"]).expect("parses");
        let SkillsAction::Link {
            names,
            all,
            to,
            yes,
        } = all.action
        else {
            panic!("expected link");
        };
        assert!(names.is_empty() && all && !yes);
        assert_eq!(to, vec![CliAgent::Claude, CliAgent::Codex]);

        let named = Skills::try_parse_from(["t", "unlink", "a", "b", "--from", "cursor", "--yes"])
            .expect("parses");
        let SkillsAction::Unlink {
            names,
            all,
            from,
            yes,
        } = named.action
        else {
            panic!("expected unlink");
        };
        assert_eq!(names, vec!["a", "b"]);
        assert!(!all && yes);
        assert_eq!(from, vec![CliAgent::Cursor]);
    }

    #[test]
    fn all_means_no_names() {
        let left = pick_names(true, vec![]);
        assert!(left.is_empty(), "{left:?}");
        assert_eq!(pick_names(false, vec!["a".to_owned()]), vec!["a"]);
    }

    #[test]
    fn hints_keep_each_folder_once_with_the_current_one_last() {
        let got = hints(
            [
                PathBuf::from("/a"),
                PathBuf::from("/b"),
                PathBuf::from("/a"),
            ],
            Some(PathBuf::from("/c")),
        );
        assert_eq!(
            got,
            vec![
                PathBuf::from("/a"),
                PathBuf::from("/b"),
                PathBuf::from("/c")
            ]
        );
        assert_eq!(
            hints([PathBuf::from("/a")], Some(PathBuf::from("/a"))),
            vec![PathBuf::from("/a")]
        );
        let left = hints([], None);
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn the_mcp_header_names_the_server_its_transport_and_where_it_comes_from() {
        let http = server(
            Transport::Http {
                url: "https://mcp.figma.com/mcp".to_owned(),
            },
            Scope::User,
            None,
        );
        assert_eq!(
            mcp_header(&http, None),
            "Copy figma (http https://mcp.figma.com/mcp from Claude Code, user)"
        );
        let stdio = server(
            Transport::Stdio {
                command: "npx".to_owned(),
                args: vec!["-y".to_owned(), "figma-mcp".to_owned()],
            },
            Scope::Project,
            Some("/home/me/app"),
        );
        assert_eq!(
            mcp_header(&stdio, Some(Path::new("/home/me"))),
            "Copy figma (stdio npx -y figma-mcp from Claude Code, project ~/app)"
        );
        let none = server(Transport::Unknown, Scope::Local, None);
        assert_eq!(
            mcp_header(&none, None),
            "Copy figma (no command or URL from Claude Code, local)"
        );
    }

    #[test]
    fn the_mcp_header_masks_credentials_in_arguments() {
        let key = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
        let leaky = server(
            Transport::Stdio {
                command: "npx".to_owned(),
                args: vec!["--token".to_owned(), key.to_owned()],
            },
            Scope::User,
            None,
        );
        assert!(!mcp_header(&leaky, None).contains(key));
    }

    #[test]
    fn the_skills_header_counts_each_skill_once() {
        let steps = vec![
            planned(Agent::ClaudeCode, "a", PlanKind::Write, "x"),
            planned(Agent::Codex, "a", PlanKind::Write, "x"),
            planned(Agent::ClaudeCode, "b", PlanKind::Skip, "x"),
        ];
        assert_eq!(
            skills_header(Verb::Link, &steps),
            "Link 2 skills from ~/.agents/skills"
        );
        assert_eq!(
            skills_header(Verb::Unlink, &steps[..1]),
            "Unlink 1 skill (links into ~/.agents/skills)"
        );
        assert!(skills_header(Verb::Link, &[]).starts_with("No skills to link"));
        assert!(skills_header(Verb::Unlink, &[]).starts_with("No skills to unlink"));
    }

    #[test]
    fn plan_rows_use_the_verb_for_writes_and_fixed_words_otherwise() {
        let steps = vec![
            planned(
                Agent::Codex,
                "figma",
                PlanKind::Write,
                "codex mcp add figma",
            ),
            planned(Agent::ClaudeCode, "figma", PlanKind::Skip, "already there"),
            planned(Agent::Cursor, "figma", PlanKind::Refuse, "add it in Cursor"),
        ];
        let run = text(plan_table(&steps, Verb::Run));
        let rows: Vec<&str> = run.lines().filter(|l| l.contains("figma")).collect();
        assert_eq!(rows.len(), 3);
        assert!(rows[0].contains("Codex") && rows[0].contains(" run "));
        assert!(rows[0].contains("codex mcp add figma"));
        assert!(rows[1].contains("Claude Code") && rows[1].contains(" skip "));
        assert!(rows[2].contains("Cursor") && rows[2].contains(" refused "));
        assert!(run.contains("AGENT") && run.contains("ACTION") && run.contains("DETAIL"));

        let link = text(plan_table(&steps[..1], Verb::Link));
        assert!(link.contains(" link "));
        let unlink = text(plan_table(&steps[..1], Verb::Unlink));
        assert!(unlink.contains(" unlink "));
    }

    #[test]
    fn plan_rows_never_shorten_the_detail() {
        let command = format!(
            "claude mcp add --scope user figma -- npx {}",
            "x".repeat(300)
        );
        let steps = vec![planned(
            Agent::ClaudeCode,
            "figma",
            PlanKind::Write,
            &command,
        )];
        assert!(text(plan_table(&steps, Verb::Run)).contains(&command));
    }

    #[test]
    fn report_rows_name_the_outcome() {
        let results = vec![
            applied(Agent::Codex, "a", Outcome::Done, "added"),
            applied(Agent::Codex, "b", Outcome::Skipped, "already there"),
            applied(Agent::Cursor, "c", Outcome::Refused, "no command"),
            applied(Agent::ClaudeCode, "d", Outcome::Failed, "not verified"),
        ];
        let out = text(report_table(&results));
        for (item, word) in [
            ("a", "done"),
            ("b", "skipped"),
            ("c", "refused"),
            ("d", "failed"),
        ] {
            let row = out
                .lines()
                .find(|l| l.contains(&format!(" {item} ")))
                .expect("row");
            assert!(row.contains(&format!(" {word} ")), "{row}");
        }
        assert!(out.contains("RESULT"));
    }

    #[test]
    fn the_footer_counts_the_changes_or_says_there_are_none() {
        assert_eq!(plan_footer(0), "Nothing to do.");
        assert_eq!(
            plan_footer(1),
            "1 change to make. Run again with --yes to apply."
        );
        assert_eq!(
            plan_footer(3),
            "3 changes to make. Run again with --yes to apply."
        );
    }

    #[test]
    fn only_refused_and_failed_steps_count_as_not_applied() {
        let report = |outcome| WriteReport {
            results: vec![applied(Agent::Codex, "a", outcome, "")],
        };
        assert!(!not_applied(&report(Outcome::Done)));
        assert!(!not_applied(&report(Outcome::Skipped)));
        assert!(not_applied(&report(Outcome::Refused)));
        assert!(not_applied(&report(Outcome::Failed)));
        assert!(!not_applied(&WriteReport::default()));
    }

    #[test]
    fn the_summary_counts_done_and_failed() {
        let report = WriteReport {
            results: vec![
                applied(Agent::Codex, "a", Outcome::Done, ""),
                applied(Agent::Codex, "b", Outcome::Done, ""),
                applied(Agent::Cursor, "c", Outcome::Failed, ""),
                applied(Agent::Cursor, "d", Outcome::Skipped, ""),
            ],
        };
        assert_eq!(report_summary(&report), "2 done, 1 failed.");
    }
}
