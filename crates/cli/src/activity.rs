//! `yardmaster prompts` and `yardmaster activity`: what you typed into agents, and the
//! commands they ran and files they changed, across sessions. Text arrives masked from
//! `yardmaster-agents`; this module only lays it out.

use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use comfy_table::Cell;
use yardmaster_agents::activity::{
    command_report, file_report, read_many, select, ActivityOptions, SessionActivity,
};
use yardmaster_agents::prompts::{
    prompts as read_prompts, PromptCoverage, PromptOptions, PromptRoots,
};
use yardmaster_agents::usage::local_format;
use yardmaster_agents::Session;
use yardmaster_core::redact::strip_control;

use super::{config::tilde, plural, truncate, ui, CliAgent};

/// `now - days`, in milliseconds since the Unix epoch; `None` for 0 (everything).
fn since_ms(days: u32) -> Option<u64> {
    if days == 0 {
        return None;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    Some(now.saturating_sub(u64::from(days) * 86_400_000))
}

/// A relative `--project` is taken from the current folder.
fn absolute(project: Option<PathBuf>) -> Option<PathBuf> {
    project.map(|p| {
        if p.is_relative() {
            std::env::current_dir().map_or(p.clone(), |dir| dir.join(&p))
        } else {
            p
        }
    })
}

fn when(at_ms: Option<u64>) -> String {
    at_ms.map_or_else(|| "-".to_owned(), |ms| local_format(ms, "%a %-d %b %H:%M"))
}

fn folder(path: Option<&Path>, home: Option<&Path>) -> String {
    path.map_or_else(|| "(no folder)".to_owned(), |p| tilde(p, home))
}

fn range(days: u32) -> String {
    if days == 0 {
        "all time".to_owned()
    } else {
        format!("the last {}", plural(days as usize, "day", "days"))
    }
}

fn session_id(sessions: &[Session], index: Option<usize>) -> Option<&str> {
    index.and_then(|i| sessions.get(i)).map(|s| s.id.as_str())
}

pub(crate) fn prompts(
    json: bool,
    query: &[String],
    agent: Option<CliAgent>,
    project: Option<PathBuf>,
    days: u32,
    limit: usize,
) -> anyhow::Result<()> {
    let started = Instant::now();
    let scan = yardmaster_agents::scan_all();
    let query = query.join(" ");
    let options = PromptOptions {
        since_ms: since_ms(days),
        agent: agent.map(CliAgent::agent),
        project: absolute(project),
        query: Some(query.clone()).filter(|q| !q.trim().is_empty()),
        limit,
    };
    let report = read_prompts(&PromptRoots::from_env(), &scan.sessions, &options);
    let elapsed = started.elapsed();

    if json {
        let rows: Vec<serde_json::Value> = report
            .prompts
            .iter()
            .map(|p| {
                serde_json::json!({
                    "agent": p.agent,
                    "at_ms": p.at_ms,
                    "cwd": p.cwd,
                    "text": p.text,
                    "source": p.source,
                    "session_id": session_id(&scan.sessions, p.session).or(p.session_id.as_deref()),
                    "session_found": p.session.is_some(),
                })
            })
            .collect();
        let out = serde_json::json!({
            "total": report.total,
            "agents": report.agents,
            "projects": report.projects,
            "skipped_lines": report.skipped_lines,
            "notes": report.notes,
            "prompts": rows,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    let home = yardmaster_agents::paths::home();
    let shown = if report.prompts.len() < report.total {
        format!(", newest {} shown", report.prompts.len())
    } else {
        String::new()
    };
    println!(
        "{} in {} ({:.2} s){shown}",
        plural(report.total, "prompt", "prompts"),
        range(days),
        elapsed.as_secs_f64()
    );
    for p in &report.prompts {
        println!();
        println!(
            "{}  {}  {}",
            when(p.at_ms),
            p.agent.label(),
            folder(p.cwd.as_deref(), home.as_deref())
        );
        println!(
            "  {}",
            truncate(&strip_control(&p.text.replace('\n', " ")), 200)
        );
    }
    let first: Vec<String> = report
        .agents
        .iter()
        .filter(|a| a.coverage == PromptCoverage::FirstPrompts)
        .map(|a| a.agent.label())
        .collect();
    if !first.is_empty() {
        println!();
        println!(
            "No prompt history kept by {}: each session's first prompt is shown.",
            first.join(", ")
        );
    }
    for note in &report.notes {
        eprintln!("note: {}", strip_control(note));
    }
    Ok(())
}

/// What `yardmaster activity` lists.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Show {
    Commands,
    Files,
}

#[allow(clippy::too_many_arguments)] // one flag each, straight from clap
pub(crate) fn activity(
    json: bool,
    show: Show,
    agent: Option<CliAgent>,
    project: Option<PathBuf>,
    days: u32,
    risky: bool,
    query: Option<String>,
    limit: usize,
) -> anyhow::Result<()> {
    let started = Instant::now();
    let scan = yardmaster_agents::scan_all();
    let options = ActivityOptions {
        since_ms: since_ms(days),
        agent: agent.map(CliAgent::agent),
        project: absolute(project),
        risky_only: risky,
        query,
        limit,
    };
    let picked = select(&scan.sessions, &options);
    let read = read_many(&scan.sessions, &picked);
    let unreadable = read.iter().filter(|(_, a)| a.is_none()).count();
    let read: Vec<(usize, &SessionActivity)> = read
        .iter()
        .filter_map(|(i, a)| a.as_ref().map(|a| (*i, a)))
        .collect();
    let elapsed = started.elapsed();
    let timing = format!(
        "{} read in {:.2} s",
        plural(picked.len(), "session", "sessions"),
        elapsed.as_secs_f64()
    );

    match show {
        Show::Commands => commands(json, &scan.sessions, &read, &options, days, &timing)?,
        Show::Files => files(json, &scan.sessions, &read, &options, days, &timing)?,
    }
    if unreadable > 0 {
        eprintln!(
            "note: {} could not be read",
            plural(unreadable, "transcript", "transcripts")
        );
    }
    Ok(())
}

fn commands(
    json: bool,
    sessions: &[Session],
    read: &[(usize, &SessionActivity)],
    options: &ActivityOptions,
    days: u32,
    timing: &str,
) -> anyhow::Result<()> {
    let report = command_report(sessions, read, options);
    if json {
        let rows: Vec<serde_json::Value> = report
            .commands
            .iter()
            .map(|c| {
                serde_json::json!({
                    "agent": c.agent,
                    "session_id": session_id(sessions, Some(c.session)),
                    "cwd": c.cwd,
                    "at_ms": c.at_ms,
                    "timed": c.timed,
                    "tool": c.tool,
                    "text": c.text,
                    "risks": c.risks,
                })
            })
            .collect();
        let out = serde_json::json!({
            "total": report.total,
            "risky": report.risky,
            "sessions": report.sessions,
            "untimed": report.untimed,
            "commands": rows,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    let what = if options.risky_only {
        "risky commands"
    } else {
        "commands"
    };
    let shown = if report.commands.len() < report.total {
        format!(", newest {} shown", report.commands.len())
    } else {
        String::new()
    };
    println!(
        "{} {what} in {} from {}, {} flagged ({timing}){shown}",
        report.total,
        range(days),
        plural(report.sessions, "session", "sessions"),
        report.risky,
    );
    if report.commands.is_empty() {
        return Ok(());
    }
    let home = yardmaster_agents::paths::home();
    let mut table = ui::table();
    table.set_header(["WHEN", "AGENT", "PROJECT", "COMMAND", "FLAGS"]);
    for c in &report.commands {
        let at = if c.timed {
            when(c.at_ms)
        } else {
            format!("~{}", when(c.at_ms))
        };
        let flags: Vec<&str> = c.risks.iter().map(|r| r.label()).collect();
        table.add_row([
            Cell::new(at),
            Cell::new(c.agent.label()),
            Cell::new(truncate(&folder(c.cwd.as_deref(), home.as_deref()), 32)),
            Cell::new(truncate(&strip_control(&c.text.replace('\n', " ")), 120)),
            Cell::new(flags.join(", ")),
        ]);
    }
    println!("{table}");
    if !report.untimed.is_empty() {
        let names: Vec<String> = report
            .untimed
            .iter()
            .map(yardmaster_core::Agent::label)
            .collect();
        println!(
            "~ {} records no time per command: the session's last activity is shown.",
            names.join(", ")
        );
    }
    Ok(())
}

fn files(
    json: bool,
    sessions: &[Session],
    read: &[(usize, &SessionActivity)],
    options: &ActivityOptions,
    days: u32,
    timing: &str,
) -> anyhow::Result<()> {
    let report = file_report(sessions, read, options);
    if json {
        let projects: Vec<serde_json::Value> = report
            .projects
            .iter()
            .map(|p| {
                let files: Vec<serde_json::Value> = p
                    .files
                    .iter()
                    .map(|f| {
                        let touches: Vec<serde_json::Value> = f
                            .touches
                            .iter()
                            .map(|t| {
                                serde_json::json!({
                                    "agent": t.agent,
                                    "session_id": session_id(sessions, Some(t.session)),
                                    "at_ms": t.at_ms,
                                    "timed": t.timed,
                                    "kind": t.kind,
                                    "tool": t.tool,
                                })
                            })
                            .collect();
                        serde_json::json!({
                            "path": f.path,
                            "relative": f.relative,
                            "last_ms": f.last_ms,
                            "changes": f.changes,
                            "agents": f.agents,
                            "touches": touches,
                        })
                    })
                    .collect();
                serde_json::json!({
                    "project": p.project,
                    "last_ms": p.last_ms,
                    "total": p.total,
                    "files": files,
                })
            })
            .collect();
        let out = serde_json::json!({
            "files": report.files,
            "changes": report.changes,
            "untimed": report.untimed,
            "projects": projects,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    println!(
        "{} changed in {} across {}, {} ({timing})",
        plural(report.files, "file", "files"),
        range(days),
        plural(report.projects.len(), "project", "projects"),
        plural(report.changes, "change", "changes"),
    );
    let home = yardmaster_agents::paths::home();
    for p in &report.projects {
        println!();
        let more = if p.files.len() < p.total {
            format!(", {} most recent shown", p.files.len())
        } else {
            String::new()
        };
        println!(
            "{}  ({}{more})",
            folder(p.project.as_deref(), home.as_deref()),
            plural(p.total, "file", "files")
        );
        for f in &p.files {
            let name = f.relative.as_deref().map_or_else(
                || tilde(&f.path, home.as_deref()),
                |r| r.display().to_string(),
            );
            let agents: Vec<String> = f.agents.iter().map(yardmaster_core::Agent::label).collect();
            println!(
                "  {:<16}  {:<11}  {}  {}",
                when(f.last_ms),
                plural(f.changes, "change", "changes"),
                agents.join(", "),
                strip_control(&truncate(&name, 100)),
            );
        }
    }
    if !report.untimed.is_empty() {
        let names: Vec<String> = report
            .untimed
            .iter()
            .map(yardmaster_core::Agent::label)
            .collect();
        println!();
        println!(
            "{} records no time per change: the session's last activity is used.",
            names.join(", ")
        );
    }
    Ok(())
}
