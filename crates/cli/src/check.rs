//! `yardmaster mcp check`: start the configured MCP servers (or reach the remote ones)
//! and see whether they answer. The checking happens in `yardmaster_agents::health`;
//! this module picks the servers, prints the table, and sets the exit code.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::bail;
use yardmaster_agents::config::{inventory, McpServer, Scope};
use yardmaster_agents::health::{
    check_servers, CheckOptions, HealthCheck, HealthOutcome, DEADLINE,
};
use yardmaster_core::redact::strip_control;
use yardmaster_core::Agent;

use super::config::tilde;
use super::write::{grid, hints, roots};
use super::{plural, ui, CliAgent};

/// Tool names listed under the table for one server.
const MAX_LISTED_TOOLS: usize = 12;

pub(crate) fn run(
    json: bool,
    name: Option<&str>,
    all: bool,
    agent: Option<CliAgent>,
) -> anyhow::Result<()> {
    let roots = roots()?;
    let scan = yardmaster_agents::scan_all();
    let hints = hints(
        scan.sessions.iter().filter_map(|s| s.cwd.clone()),
        std::env::current_dir().ok(),
    );
    let inv = inventory(&roots, &hints);
    let picked = select(&inv.mcp, name, all, agent.map(CliAgent::agent))?;
    if !json {
        eprintln!(
            "Starting {} to check {} (each stops within {} s)…",
            plural(picked.servers.len(), "server", "servers"),
            if picked.servers.len() == 1 {
                "it"
            } else {
                "them"
            },
            DEADLINE.as_secs()
        );
    }
    let checks = check_servers(&picked.servers, &CheckOptions::new(roots.home.clone()));
    if json {
        println!("{}", serde_json::to_string_pretty(&checks)?);
    } else {
        let home = yardmaster_agents::paths::home();
        println!("{}", results_table(&checks, home.as_deref()));
        print_tools(&checks);
        println!("{}", summary(&checks, picked.skipped));
    }
    if any_failed(&checks) {
        std::process::exit(2);
    }
    Ok(())
}

/// The servers to check, and how many disabled ones `--all` left out.
#[derive(Debug)]
struct Picked<'a> {
    servers: Vec<&'a McpServer>,
    skipped: usize,
}

/// Servers by name (every entry with that name, disabled or not) or all enabled ones,
/// limited to one agent when given.
fn select<'a>(
    servers: &'a [McpServer],
    name: Option<&str>,
    all: bool,
    agent: Option<Agent>,
) -> anyhow::Result<Picked<'a>> {
    let in_agent: Vec<&McpServer> = servers
        .iter()
        .filter(|s| agent.as_ref().is_none_or(|a| s.agent == *a))
        .collect();
    let mut skipped = 0;
    let picked: Vec<&McpServer> = match name {
        Some(name) => in_agent
            .iter()
            .copied()
            .filter(|s| s.name == name)
            .collect(),
        None if all => {
            skipped = in_agent.iter().filter(|s| !s.enabled).count();
            in_agent.iter().copied().filter(|s| s.enabled).collect()
        }
        None => bail!("name a server or pass --all"),
    };
    if picked.is_empty() {
        bail!("{}", nothing_message(&in_agent, name, skipped, agent));
    }
    Ok(Picked {
        servers: picked,
        skipped,
    })
}

/// Why nothing was selected, with the names that exist.
fn nothing_message(
    in_agent: &[&McpServer],
    name: Option<&str>,
    skipped: usize,
    agent: Option<Agent>,
) -> String {
    let whose = agent.map_or_else(String::new, |a| format!(" for {}", a.label()));
    let mut names: Vec<&str> = in_agent.iter().map(|s| s.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let available = if names.is_empty() {
        format!("no MCP servers are configured{whose}")
    } else {
        format!("available{whose}: {}", names.join(", "))
    };
    match name {
        Some(name) => format!("no MCP server named '{name}'{whose} ({available})"),
        None if skipped > 0 => format!(
            "no enabled MCP servers to check{whose}; {} disabled (name one to check it anyway)",
            plural(skipped, "server is", "servers are")
        ),
        None => format!("no MCP servers to check ({available})"),
    }
}

/// Failed or timed out. A server that needs a sign-in is not a failure.
fn any_failed(checks: &[HealthCheck]) -> bool {
    checks
        .iter()
        .any(|c| matches!(c.outcome, HealthOutcome::Failed | HealthOutcome::TimedOut))
}

fn scope_cell(scope: Scope, project: Option<&PathBuf>, home: Option<&Path>) -> String {
    match project {
        Some(project) if scope != Scope::User => {
            format!("{} {}", scope.label(), tilde(project, home))
        }
        _ => scope.label().to_owned(),
    }
}

/// `120 ms`, `1.4 s`.
fn time_text(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{}.{} s", ms / 1000, (ms % 1000) / 100)
    }
}

/// `3`, `200+` when the server has more tools than were kept, `-` when none.
fn tools_cell(check: &HealthCheck) -> String {
    if check.outcome != HealthOutcome::Ok {
        return String::new();
    }
    format!(
        "{}{}",
        check.tools.len(),
        if check.more_tools { "+" } else { "" }
    )
}

/// What the server called itself when it answered, else the sentence from the check.
fn detail_cell(check: &HealthCheck) -> String {
    let text = match (&check.outcome, &check.server_name) {
        (HealthOutcome::Ok, Some(name)) => match &check.server_version {
            Some(version) => format!("{name} {version}"),
            None => name.clone(),
        },
        _ => check.detail.clone(),
    };
    strip_control(&text)
}

fn results_table(checks: &[HealthCheck], home: Option<&Path>) -> comfy_table::Table {
    let mut table = grid([
        "SERVER", "AGENT", "SCOPE", "RESULT", "TOOLS", "TIME", "DETAIL",
    ]);
    for c in checks {
        table.add_row([
            strip_control(&c.name),
            c.agent.label(),
            scope_cell(c.scope, c.project.as_ref(), home),
            c.outcome.label().to_owned(),
            tools_cell(c),
            time_text(c.elapsed_ms),
            detail_cell(c),
        ]);
    }
    table
}

/// `fake (Claude Code): a, b, c … 4 more` for one server that answered.
fn tool_line(check: &HealthCheck) -> Option<String> {
    if check.outcome != HealthOutcome::Ok || check.tools.is_empty() {
        return None;
    }
    let shown: Vec<String> = check
        .tools
        .iter()
        .take(MAX_LISTED_TOOLS)
        .map(|t| strip_control(t))
        .collect();
    let hidden = check.tools.len().saturating_sub(MAX_LISTED_TOOLS);
    let mut line = format!(
        "{} ({}): {}",
        strip_control(&check.name),
        check.agent.label(),
        shown.join(", ")
    );
    if hidden > 0 {
        let _ = write!(line, " {}", ui::more(hidden, "", ""));
        if check.more_tools {
            line.push('+');
        }
    } else if check.more_tools {
        line.push_str(" …");
    }
    Some(line)
}

fn print_tools(checks: &[HealthCheck]) {
    let lines: Vec<String> = checks.iter().filter_map(tool_line).collect();
    if lines.is_empty() {
        return;
    }
    println!();
    println!("Tools:");
    for line in lines {
        println!("  {line}");
    }
}

/// `2 ok, 1 failed`, plus a note on the disabled servers `--all` left out.
fn summary(checks: &[HealthCheck], skipped: usize) -> String {
    let outcomes = [
        HealthOutcome::Ok,
        HealthOutcome::NeedsSignIn,
        HealthOutcome::Failed,
        HealthOutcome::TimedOut,
        HealthOutcome::NotChecked,
    ];
    let parts: Vec<String> = outcomes
        .into_iter()
        .filter_map(|o| {
            let n = checks.iter().filter(|c| c.outcome == o).count();
            (n > 0).then(|| format!("{n} {}", o.label()))
        })
        .collect();
    let mut out = format!("\n{}.", parts.join(", "));
    if skipped > 0 {
        let _ = write!(
            out,
            " Skipped {} (name one to check it anyway).",
            plural(skipped, "disabled server", "disabled servers")
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use yardmaster_agents::config::Transport;

    fn server(agent: Agent, name: &str, enabled: bool) -> McpServer {
        McpServer {
            agent,
            name: name.to_owned(),
            scope: Scope::User,
            project: None,
            source: PathBuf::from("/home/me/.claude.json"),
            transport: Transport::Stdio {
                command: "x".to_owned(),
                args: Vec::new(),
            },
            enabled,
            env_keys: Vec::new(),
            has_secrets: false,
            identity: String::new(),
        }
    }

    fn check(outcome: HealthOutcome) -> HealthCheck {
        HealthCheck {
            agent: Agent::ClaudeCode,
            name: "fake".to_owned(),
            scope: Scope::User,
            project: None,
            source: PathBuf::from("/home/me/.claude.json"),
            transport: "stdio",
            target: "x".to_owned(),
            outcome,
            server_name: None,
            server_version: None,
            protocol: None,
            tools: Vec::new(),
            more_tools: false,
            elapsed_ms: 40,
            detail: "it exited".to_owned(),
        }
    }

    fn text(mut table: comfy_table::Table) -> String {
        table.force_no_tty();
        table.to_string()
    }

    #[test]
    fn a_name_picks_every_entry_even_disabled() {
        let all = [
            server(Agent::ClaudeCode, "figma", true),
            server(Agent::Codex, "figma", false),
            server(Agent::Codex, "other", true),
        ];
        let got = select(&all, Some("figma"), false, None).expect("picked");
        assert_eq!(got.servers.len(), 2);
        assert_eq!(got.skipped, 0);
        let one = select(&all, Some("figma"), false, Some(Agent::Codex)).expect("picked");
        assert_eq!(one.servers.len(), 1);
    }

    #[test]
    fn all_skips_the_disabled_and_counts_them() {
        let all = [
            server(Agent::ClaudeCode, "a", true),
            server(Agent::Codex, "b", false),
            server(Agent::Codex, "c", false),
        ];
        let got = select(&all, None, true, None).expect("picked");
        assert_eq!(got.servers.len(), 1);
        assert_eq!(got.skipped, 2);
        assert!(select(&all, None, true, Some(Agent::Cursor)).is_err());
    }

    #[test]
    fn nothing_matching_lists_the_names_there_are() {
        let all = [
            server(Agent::ClaudeCode, "zeta", true),
            server(Agent::Codex, "alpha", true),
            server(Agent::Codex, "alpha", true),
        ];
        let err = select(&all, Some("nope"), false, None)
            .expect_err("no match")
            .to_string();
        assert!(
            err.contains("'nope'") && err.contains("alpha, zeta"),
            "{err}"
        );
        let none = select(&[], None, true, None)
            .expect_err("empty")
            .to_string();
        assert!(none.contains("no MCP servers are configured"), "{none}");
        let off = [server(Agent::Codex, "a", false)];
        let err = select(&off, None, true, None)
            .expect_err("all off")
            .to_string();
        assert!(err.contains("1 server is disabled"), "{err}");
    }

    #[test]
    fn failed_and_timed_out_fail_but_a_sign_in_does_not() {
        assert!(!any_failed(&[]));
        assert!(!any_failed(&[
            check(HealthOutcome::Ok),
            check(HealthOutcome::NeedsSignIn),
            check(HealthOutcome::NotChecked),
        ]));
        assert!(any_failed(&[
            check(HealthOutcome::Ok),
            check(HealthOutcome::Failed)
        ]));
        assert!(any_failed(&[check(HealthOutcome::TimedOut)]));
    }

    #[test]
    fn times_read_in_ms_then_seconds() {
        assert_eq!(time_text(0), "0 ms");
        assert_eq!(time_text(999), "999 ms");
        assert_eq!(time_text(1000), "1.0 s");
        assert_eq!(time_text(10_450), "10.4 s");
    }

    #[test]
    fn the_table_shows_the_server_name_when_ok_and_the_detail_otherwise() {
        let mut ok = check(HealthOutcome::Ok);
        ok.server_name = Some("fake-server".to_owned());
        ok.server_version = Some("1.2.3".to_owned());
        ok.tools = vec!["a".to_owned(), "b".to_owned()];
        ok.more_tools = true;
        let bad = check(HealthOutcome::Failed);
        let out = text(results_table(&[ok, bad], None));
        let ok_row = out.lines().find(|l| l.contains(" ok ")).expect("ok row");
        assert!(
            ok_row.contains("fake-server 1.2.3") && ok_row.contains("2+"),
            "{ok_row}"
        );
        let bad_row = out.lines().find(|l| l.contains("failed")).expect("row");
        assert!(bad_row.contains("it exited"), "{bad_row}");
        for word in [
            "SERVER", "AGENT", "SCOPE", "RESULT", "TOOLS", "TIME", "DETAIL",
        ] {
            assert!(out.contains(word));
        }
    }

    #[test]
    fn tool_lines_cap_at_twelve_names() {
        let mut ok = check(HealthOutcome::Ok);
        ok.tools = (0..15).map(|i| format!("t{i}")).collect();
        let line = tool_line(&ok).expect("line");
        assert!(line.contains("t11") && !line.contains("t12"), "{line}");
        assert!(line.ends_with("… and 3 more"), "{line}");
        ok.more_tools = true;
        assert!(tool_line(&ok).expect("line").ends_with("… and 3 more+"));
        assert!(tool_line(&check(HealthOutcome::Failed)).is_none());
        assert!(tool_line(&check(HealthOutcome::Ok)).is_none());
    }

    #[test]
    fn the_summary_counts_each_result_and_the_skipped() {
        let checks = [
            check(HealthOutcome::Ok),
            check(HealthOutcome::Ok),
            check(HealthOutcome::Failed),
        ];
        assert_eq!(summary(&checks, 0), "\n2 ok, 1 failed.");
        assert!(summary(&checks, 2).contains("Skipped 2 disabled servers"));
    }

    #[test]
    fn the_scope_names_the_project_only_below_user_level() {
        let project = PathBuf::from("/home/me/app");
        let home = Path::new("/home/me");
        assert_eq!(scope_cell(Scope::User, None, Some(home)), "user");
        assert_eq!(
            scope_cell(Scope::Local, Some(&project), Some(home)),
            "local ~/app"
        );
        assert_eq!(scope_cell(Scope::User, Some(&project), Some(home)), "user");
    }
}
