//! `yardmaster config`: what the agents load from disk (MCP servers, skills, rule
//! files, hooks, permissions) and what deserves a look.

use std::path::{Path, PathBuf};

use anyhow::bail;
use clap::ValueEnum;
use comfy_table::Table;
use yardmaster_agents::config::{
    tokens_label, ConfigUsage, DriftState, Finding, Inventory, ProjectBudget, RuleFile, Scope,
    Severity, Skill, SkillLink, Transport,
};
use yardmaster_core::Agent;

use super::ui::{self, Tone};
use super::{human_bytes, plural, truncate, CliAgent};

/// A section of the report.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum What {
    Mcp,
    Skills,
    Rules,
    Hooks,
    Permissions,
    Findings,
    /// What every session in a project starts with, estimated in tokens
    Budget,
    Files,
}

pub(crate) fn run(
    json: bool,
    what: &[What],
    project: Option<PathBuf>,
    agent: Option<CliAgent>,
    limit: usize,
    count_usage: bool,
) -> anyhow::Result<()> {
    let scan = yardmaster_agents::scan_all();
    let Some(mut inv) = yardmaster_agents::inventory_for(&scan.sessions) else {
        bail!("no home directory known");
    };
    if let Some(dir) = project {
        filter_project(&mut inv, &dir);
    }
    if let Some(agent) = agent {
        filter_agent(&mut inv, agent);
    }
    let mut usage = count_usage.then(|| {
        let started = std::time::Instant::now();
        let usage = yardmaster_agents::config::usage(&inv, &scan.sessions);
        eprintln!(
            "note: counted usage in {} transcripts ({}) in {:.1} s",
            usage.sessions,
            human_bytes(usage.bytes),
            started.elapsed().as_secs_f64()
        );
        usage
    });
    if json {
        filter_for_json(&mut inv, usage.as_mut(), what, limit);
        let mut value = serde_json::to_value(&inv)?;
        if let (Some(usage), Some(object)) = (&usage, value.as_object_mut()) {
            object.insert("usage".to_owned(), serde_json::to_value(usage)?);
        }
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }

    let home = yardmaster_agents::paths::home();
    let home = home.as_deref();
    let wants = |w: What| what.is_empty() || what.contains(&w);
    let groups = inv.mcp_groups();
    let warnings = inv
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Warn)
        .count();
    println!(
        "{} · {} · {} · {} · {} · {}",
        plural(groups.len(), "MCP server", "MCP servers"),
        plural(inv.skills.len(), "skill", "skills"),
        plural(inv.rules.len(), "rule file", "rule files"),
        plural(inv.hooks.len(), "hook", "hooks"),
        plural(warnings, "warning", "warnings"),
        plural(inv.projects.len(), "project", "projects"),
    );
    println!();

    if wants(What::Findings) {
        findings(&inv, home, limit);
    }
    if wants(What::Budget) {
        budgets(&inv.budgets, home, limit);
    }
    if wants(What::Mcp) {
        mcp(&inv, &groups, home, limit);
    }
    if wants(What::Skills) {
        skills(&inv, limit);
    }
    if let Some(usage) = &usage {
        if wants(What::Mcp) || wants(What::Skills) {
            usage_section(usage, limit);
        }
    }
    if wants(What::Rules) {
        rules(&inv, home, limit);
    }
    if wants(What::Hooks) {
        hooks(&inv, home, limit);
    }
    if wants(What::Permissions) {
        permissions(&inv, home, limit);
    }
    if wants(What::Files) {
        files(&inv, home, limit);
    }
    for note in scan.notes.iter().chain(&inv.notes) {
        eprintln!("note: {note}");
    }
    Ok(())
}

fn in_project(item: Option<&PathBuf>, raw: &Path, canonical: &Path) -> bool {
    item.is_none_or(|p| p == raw || p == canonical)
}

fn filter_project(inv: &mut Inventory, dir: &Path) {
    let canonical = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let keep = |p: Option<&PathBuf>| in_project(p, dir, &canonical);
    inv.projects = vec![canonical.clone()];
    inv.mcp.retain(|m| keep(m.project.as_ref()));
    for skill in &mut inv.skills {
        skill.installs.retain(|i| keep(i.project.as_ref()));
        retain_problems(skill);
    }
    inv.skills
        .retain(|s| !s.installs.is_empty() || s.canonical.is_some());
    inv.rules.retain(|r| keep(r.project.as_ref()));
    inv.drift.retain(|d| keep(d.project.as_ref()));
    inv.hooks.retain(|h| keep(h.project.as_ref()));
    inv.permissions.retain(|p| keep(p.project.as_ref()));
    inv.findings.retain(|f| keep(f.project.as_ref()));
    inv.remove_lines.retain(|r| keep(r.project.as_ref()));
    inv.sources.retain(|s| keep(s.project.as_ref()));
    inv.budgets
        .retain(|b| b.project == canonical || b.project == dir);
}

fn filter_for_json(
    inv: &mut Inventory,
    usage: Option<&mut ConfigUsage>,
    what: &[What],
    limit: usize,
) {
    let wants = |w: What| what.is_empty() || what.contains(&w);
    if !wants(What::Mcp) {
        inv.mcp.clear();
    } else if limit > 0 {
        inv.mcp.truncate(limit);
    }
    if !wants(What::Skills) {
        inv.skills.clear();
        inv.skill_hosts.clear();
    } else if limit > 0 {
        inv.skills.truncate(limit);
    }
    if !wants(What::Rules) {
        inv.rules.clear();
        inv.drift.clear();
    } else if limit > 0 {
        inv.rules.truncate(limit);
        inv.drift.truncate(limit);
    }
    if !wants(What::Hooks) {
        inv.hooks.clear();
    } else if limit > 0 {
        inv.hooks.truncate(limit);
    }
    if !wants(What::Permissions) {
        inv.permissions.clear();
    } else if limit > 0 {
        inv.permissions.truncate(limit);
    }
    if !wants(What::Findings) {
        inv.findings.clear();
        inv.remove_lines.clear();
    } else if limit > 0 {
        inv.findings.truncate(limit);
    }
    if !wants(What::Budget) {
        inv.budgets.clear();
    } else if limit > 0 {
        inv.budgets.truncate(limit);
    }
    if !wants(What::Files) {
        inv.sources.clear();
    } else if limit > 0 {
        inv.sources.truncate(limit);
    }
    if let Some(usage) = usage {
        if !wants(What::Mcp) {
            usage.mcp.clear();
        } else if limit > 0 {
            usage.mcp.truncate(limit);
        }
        if !wants(What::Skills) {
            usage.skills.clear();
        } else if limit > 0 {
            usage.skills.truncate(limit);
        }
    }
}

fn filter_agent(inv: &mut Inventory, filter: CliAgent) {
    inv.mcp.retain(|m| filter.matches(&m.agent));
    for skill in &mut inv.skills {
        skill.installs.retain(|i| filter.matches(&i.agent));
        retain_problems(skill);
    }
    inv.skills
        .retain(|s| !s.installs.is_empty() || s.canonical.is_some());
    inv.rules.retain(|r| r.readers.contains(&filter.agent()));
    inv.hooks.retain(|h| filter.matches(&h.agent));
    inv.permissions.retain(|p| filter.matches(&p.agent));
    inv.sources.retain(|s| filter.matches(&s.agent));
    inv.findings
        .retain(|f| f.agent.as_ref().is_none_or(|a| filter.matches(a)));
    inv.remove_lines
        .retain(|r| r.agent.as_ref().is_none_or(|a| filter.matches(a)));
    for budget in &mut inv.budgets {
        budget.agents.retain(|b| filter.matches(&b.agent));
    }
    inv.budgets.retain(|b| !b.agents.is_empty());
    inv.skill_hosts.retain(|h| filter.matches(&h.agent));
}

/// Keep the problems of the files still in view: the canonical copy's and those of the
/// installs that survived a filter.
fn retain_problems(skill: &mut Skill) {
    let canonical = skill.canonical.clone();
    let installs: Vec<PathBuf> = skill.installs.iter().map(|i| i.path.clone()).collect();
    skill.problems.retain(|p| {
        canonical.as_ref().is_some_and(|c| p.path.starts_with(c))
            || installs.iter().any(|i| p.path.starts_with(i))
    });
}

pub(crate) fn tilde(path: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home {
        if path == home {
            return "~".to_owned();
        }
        if let Ok(rest) = path.strip_prefix(home) {
            // `~/a/b` on every OS, as the app shows it.
            let rest = rest.display().to_string();
            let rest = if cfg!(windows) {
                rest.replace('\\', "/")
            } else {
                rest
            };
            return format!("~/{rest}");
        }
    }
    path.display().to_string()
}

fn table(header: &[&str]) -> Table {
    let mut table = ui::table();
    table.set_header(header.iter().copied());
    table
}

fn section(title: &str) {
    println!("{title}");
}

/// Print `table` with at most `limit` of `total` rows (0 = all) and the trailing
/// blank line; `none` when there are no rows.
fn finish(table: &Table, total: usize, shown: usize) {
    if total == 0 {
        println!("none\n");
        return;
    }
    println!("{table}");
    if total > shown {
        println!("{}", ui::more(total - shown, "", ""));
    }
    println!();
}

fn cap(limit: usize, total: usize) -> usize {
    if limit == 0 {
        total
    } else {
        limit.min(total)
    }
}

fn findings(inv: &Inventory, home: Option<&Path>, limit: usize) {
    section("FINDINGS");
    let shown = cap(limit, inv.findings.len());
    if inv.findings.is_empty() {
        println!("none\n");
        return;
    }
    for f in inv.findings.iter().take(shown) {
        println!("{}", finding_line(f, home));
        if let Some(line) = inv.remove_line(f) {
            for (i, text) in line.lines().enumerate() {
                let label = if i == 0 { "remove: " } else { "        " };
                println!("      {label}{text}");
            }
        }
    }
    if inv.findings.len() > shown {
        println!("{}", ui::more(inv.findings.len() - shown, "", ""));
    }
    println!();
}

fn finding_line(f: &Finding, home: Option<&Path>) -> String {
    let level = match f.severity {
        Severity::Warn => ui::paint(Tone::Warn, "WARN"),
        Severity::Info => "info".to_owned(),
    };
    format!("{level}  {}  {}", f.message, tilde(&f.source, home))
}

fn mcp(
    inv: &Inventory,
    groups: &[yardmaster_agents::config::McpGroup],
    home: Option<&Path>,
    limit: usize,
) {
    section("MCP SERVERS");
    let shown = cap(limit, groups.len());
    let mut t = table(&["NAME", "HOW", "AGENTS"]);
    for g in groups.iter().take(shown) {
        let how = g.members.first().and_then(|i| inv.mcp.get(*i)).map_or_else(
            || "?".to_owned(),
            |m| match &m.transport {
                Transport::Unknown => "?".to_owned(),
                other => truncate(&other.label(), 60),
            },
        );
        let agents = g
            .members
            .iter()
            .filter_map(|i| inv.mcp.get(*i))
            .map(|m| {
                let mut s = m.agent.label();
                if !inv.in_written_file(m) {
                    // The second Claude Code state file; `mcp copy` writes the first.
                    s = format!("{s} ({})", tilde(&m.source, home));
                }
                match m.scope {
                    Scope::User => {}
                    Scope::Project => s.push_str(" (project)"),
                    Scope::Local => s.push_str(" (local)"),
                }
                if !m.enabled {
                    s.push_str(" (off)");
                }
                if m.has_secrets {
                    s.push_str(" (secret in file)");
                }
                s
            })
            .collect::<Vec<_>>()
            .join(", ");
        t.add_row([g.name.clone(), how, agents]);
    }
    finish(&t, groups.len(), shown);
}

fn skills(inv: &Inventory, limit: usize) {
    section("SKILLS");
    let shown = cap(limit, inv.skills.len());
    let mut header = vec!["NAME".to_owned(), "DESCRIPTION".to_owned()];
    header.extend(inv.skill_hosts.iter().map(|h| h.agent.label()));
    header.push("CANONICAL".to_owned());
    header.push("PROBLEMS".to_owned());
    let mut t = ui::table();
    t.set_header(header);
    for s in inv.skills.iter().take(shown) {
        let mut row = vec![
            s.name.clone(),
            truncate(s.description.as_deref().unwrap_or(""), 50),
        ];
        for host in &inv.skill_hosts {
            let cell = s
                .installs
                .iter()
                .find(|i| i.agent == host.agent && i.scope == Scope::User)
                .map_or("—", |i| match (i.link, i.in_sync) {
                    (SkillLink::Link, _) => "link",
                    (SkillLink::Copy, Some(false)) => "copy, stale",
                    (SkillLink::Copy, _) => "copy",
                    (SkillLink::Native, _) => "own",
                });
            row.push(cell.to_owned());
        }
        row.push(if s.canonical.is_some() { "yes" } else { "no" }.to_owned());
        row.push(problem_cell(s));
        t.add_row(row);
    }
    finish(&t, inv.skills.len(), shown);
}

/// What is wrong with a skill's `SKILL.md`: each kind once, in the order found (the
/// sentences are in FINDINGS), or a dash.
fn problem_cell(skill: &Skill) -> String {
    let mut labels: Vec<&str> = Vec::new();
    for problem in &skill.problems {
        let label = problem.code.label();
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    if labels.is_empty() {
        "—".to_owned()
    } else {
        labels.join(", ")
    }
}

fn rules(inv: &Inventory, home: Option<&Path>, limit: usize) {
    section("RULES");
    let shown = cap(limit, inv.rules.len());
    let mut t = table(&[
        "FILE",
        "READ BY",
        "LINES",
        "SIZE",
        "TOKENS (est.)",
        "LOADED IN",
    ]);
    for r in inv.rules.iter().take(shown) {
        t.add_row([
            tilde(&r.path, home),
            r.readers
                .iter()
                .map(Agent::label)
                .collect::<Vec<_>>()
                .join(", "),
            r.lines.to_string(),
            human_bytes(r.bytes),
            tokens_label(r.tokens),
            loaded_in(r, home),
        ]);
    }
    if inv.rules.is_empty() {
        println!("none");
    } else {
        println!("{t}");
        if inv.rules.len() > shown {
            println!("{}", ui::more(inv.rules.len() - shown, "", ""));
        }
    }
    for d in &inv.drift {
        let state = match d.state {
            DriftState::Same => "same",
            DriftState::Linked => "linked",
            DriftState::Imported => "imported",
            DriftState::Different => "DIFFERENT",
        };
        let name = |p: &Path| {
            p.file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
        };
        let place = d
            .project
            .as_deref()
            .map_or_else(|| "~".to_owned(), |p| tilde(p, home));
        println!("{} ↔ {} in {place}: {state}", name(&d.left), name(&d.right));
    }
    println!();
}

/// `every project`, one project, or the first and a count.
fn loaded_in(rule: &RuleFile, home: Option<&Path>) -> String {
    if rule.reach.every_project {
        return "every project".to_owned();
    }
    match rule.reach.projects.as_slice() {
        [] => "no known project".to_owned(),
        [one] => tilde(one, home),
        [first, rest @ ..] => format!("{} and {} more", tilde(first, home), rest.len()),
    }
}

/// What every session in a project starts with, estimated.
fn budgets(budgets: &[ProjectBudget], home: Option<&Path>, limit: usize) {
    section("CONTEXT BUDGET (estimate: characters / 4; MCP tool schemas are not on disk)");
    let shown = cap(limit, budgets.len());
    let mut t = table(&["PROJECT", "AGENT", "STARTS WITH", "OF WHICH"]);
    for b in budgets.iter().take(shown) {
        for a in &b.agents {
            t.add_row([
                tilde(&b.project, home),
                a.agent.label(),
                a.label(),
                a.parts_label(),
            ]);
        }
    }
    finish(&t, budgets.len(), shown);
}

/// MCP server and skill use over the window.
fn usage_section(usage: &ConfigUsage, limit: usize) {
    section(&format!(
        "USAGE, LAST {} DAYS ({} transcripts; counts only; skills by the Skill tool)",
        usage.days, usage.sessions
    ));
    let total = usage.mcp.len() + usage.skills.len();
    let shown = cap(limit, total);
    let mut t = table(&["KIND", "NAME", "AGENT", "USED"]);
    let rows = usage
        .mcp
        .iter()
        .map(|u| ("MCP server", u))
        .chain(usage.skills.iter().map(|u| ("skill", u)));
    for (kind, u) in rows.take(shown) {
        t.add_row([
            kind.to_owned(),
            u.name.clone(),
            u.agent.label(),
            u.label(usage.days),
        ]);
    }
    finish(&t, total, shown);
}

fn with_project(scope: Scope, project: Option<&PathBuf>, home: Option<&Path>) -> String {
    match (scope, project) {
        (Scope::User, _) | (_, None) => scope.label().to_owned(),
        (_, Some(p)) => format!("{} {}", scope.label(), tilde(p, home)),
    }
}

fn hooks(inv: &Inventory, home: Option<&Path>, limit: usize) {
    section("HOOKS");
    let shown = cap(limit, inv.hooks.len());
    let mut t = table(&["AGENT", "EVENT", "MATCHER", "KIND", "COMMAND", "SCOPE"]);
    for h in inv.hooks.iter().take(shown) {
        t.add_row([
            h.agent.label(),
            h.event.clone(),
            h.matcher.clone().unwrap_or_else(|| "*".to_owned()),
            h.kind.clone(),
            truncate(h.command.as_deref().unwrap_or(""), 70),
            with_project(h.scope, h.project.as_ref(), home),
        ]);
    }
    finish(&t, inv.hooks.len(), shown);
}

fn permissions(inv: &Inventory, home: Option<&Path>, limit: usize) {
    section("PERMISSIONS");
    let shown = cap(limit, inv.permissions.len());
    let mut t = table(&["AGENT", "SETTING", "VALUE", "SCOPE"]);
    for p in inv.permissions.iter().take(shown) {
        t.add_row([
            p.agent.label(),
            p.setting.clone(),
            truncate(&p.values.join(", "), 70),
            with_project(p.scope, p.project.as_ref(), home),
        ]);
    }
    finish(&t, inv.permissions.len(), shown);
}

fn files(inv: &Inventory, home: Option<&Path>, limit: usize) {
    section("FILES");
    let shown = cap(limit, inv.sources.len());
    let mut t = table(&["FILE", "AGENT", "SIZE", "PROBLEM"]);
    for s in inv.sources.iter().take(shown) {
        t.add_row([
            tilde(&s.path, home),
            s.agent.label(),
            human_bytes(s.bytes),
            s.problem.clone().unwrap_or_default(),
        ]);
    }
    finish(&t, inv.sources.len(), shown);
}

#[cfg(test)]
mod tests {
    use super::*;
    use yardmaster_agents::config::{SkillInstall, SkillProblem, SkillProblemCode};

    fn problem(path: &str, code: SkillProblemCode) -> SkillProblem {
        SkillProblem {
            path: PathBuf::from(path),
            code,
            detail: String::new(),
        }
    }

    fn skill() -> Skill {
        Skill {
            name: "s".into(),
            description: None,
            canonical: Some(PathBuf::from("/canon/s")),
            installs: vec![SkillInstall {
                agent: Agent::ClaudeCode,
                scope: Scope::User,
                project: None,
                path: PathBuf::from("/claude/s"),
                link: SkillLink::Copy,
                in_sync: Some(true),
            }],
            problems: vec![
                problem("/canon/s/SKILL.md", SkillProblemCode::NoName),
                problem("/canon/s/SKILL.md", SkillProblemCode::LongBody),
                problem("/claude/s/SKILL.md", SkillProblemCode::NoName),
            ],
        }
    }

    #[test]
    fn problem_cell_lists_each_kind_once() {
        assert_eq!(problem_cell(&skill()), "no_name, long_body");
        let mut clean = skill();
        clean.problems.clear();
        assert_eq!(problem_cell(&clean), "—");
    }

    #[test]
    fn a_filter_keeps_the_problems_of_files_still_shown() {
        let mut s = skill();
        s.installs.clear();
        retain_problems(&mut s);
        let paths: Vec<_> = s.problems.iter().map(|p| p.path.clone()).collect();
        assert_eq!(paths, vec![Path::new("/canon/s/SKILL.md"); 2]);

        let mut s = skill();
        s.canonical = None;
        retain_problems(&mut s);
        assert_eq!(s.problems.len(), 1);
        assert!(s.problems[0].path.starts_with("/claude"));
    }

    #[test]
    fn filter_for_json_honors_what_and_limit() {
        use yardmaster_agents::config::{FindingCode, Hook, McpServer};
        let mcp = |name: &str| McpServer {
            agent: Agent::ClaudeCode,
            name: name.into(),
            scope: Scope::User,
            project: None,
            source: PathBuf::from("/h/.claude.json"),
            transport: Transport::Unknown,
            enabled: true,
            env_keys: Vec::new(),
            has_secrets: false,
            identity: name.into(),
        };
        let mut inv = Inventory {
            mcp: vec![mcp("a"), mcp("b"), mcp("c")],
            skills: vec![skill()],
            hooks: vec![Hook {
                agent: Agent::ClaudeCode,
                scope: Scope::User,
                project: None,
                event: "PreToolUse".into(),
                matcher: None,
                kind: "command".into(),
                command: None,
                timeout_s: None,
                source: PathBuf::from("/h/.claude/settings.json"),
            }],
            findings: vec![Finding {
                severity: Severity::Warn,
                code: FindingCode::BlanketAllow,
                agent: Some(Agent::ClaudeCode),
                scope: Scope::User,
                project: None,
                source: PathBuf::from("/h/.claude/settings.json"),
                message: "warn".into(),
            }],
            ..Inventory::default()
        };
        filter_for_json(&mut inv, None, &[What::Mcp], 2);
        assert_eq!(inv.mcp.len(), 2);
        assert!(inv.skills.is_empty());
        assert!(inv.hooks.is_empty());
        assert!(inv.findings.is_empty());
    }
}
