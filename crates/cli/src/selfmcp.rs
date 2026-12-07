//! `yardmaster mcp connect | disconnect | status | tools`: Yardmaster's own MCP server and
//! the agents that start it. Adding and removing go through
//! `yardmaster_agents::write::connect` (each agent's own `mcp add` / `mcp remove`, dry
//! run unless `--yes`); the tool switches are `mcp.disabled_tools` in the one config file.

use std::path::PathBuf;

use anyhow::bail;
use yardmaster_agents::write::{
    apply_mcp_disconnect, plan_mcp_connect, plan_mcp_disconnect, self_status, McpRemovePlan,
    Planned, SelfCommand, SelfState, WriteReport,
};
use yardmaster_core::Config;

use super::config::tilde;
use super::ui::{self, Tone};
use super::write::{agents, execute, roots, Plan, Verb};
use super::CliAgent;

const MCP_BINARY: &str = "yardmaster-mcp";

impl Plan for McpRemovePlan {
    fn steps(&self) -> &[Planned] {
        McpRemovePlan::steps(self)
    }
    fn writes(&self) -> usize {
        McpRemovePlan::writes(self)
    }
    fn apply(&self) -> WriteReport {
        apply_mcp_disconnect(self)
    }
    fn to_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(self)
    }
}

/// The file name of the standalone server on this OS.
fn binary_name() -> String {
    format!("{MCP_BINARY}{}", std::env::consts::EXE_SUFFIX)
}

/// The command agents run: `--program` when given (the app binary gets `--mcp`), else
/// `yardmaster-mcp` on `PATH` (a stable path such as Homebrew's `bin`, which survives
/// upgrades), else the one next to this binary.
fn self_command(program: Option<PathBuf>) -> anyhow::Result<SelfCommand> {
    if let Some(program) = program {
        let program = if program.is_absolute() {
            program
        } else {
            std::env::current_dir()?.join(program)
        };
        let stem = program
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        return Ok(if stem == MCP_BINARY {
            SelfCommand::standalone(program)
        } else {
            SelfCommand::app(program)
        });
    }
    let name = binary_name();
    let on_path = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .filter(|d| d.is_absolute())
            .map(|d| d.join(&name))
            .find(|p| p.is_file())
    });
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(&name)))
        .filter(|p| p.is_file());
    match on_path.or(sibling) {
        Some(found) => Ok(SelfCommand::standalone(found)),
        None => bail!(
            "{name} was not found on PATH or next to this binary; install it with the CLI, \
             or pass --program <path to yardmaster-mcp or the Yardmaster app binary>"
        ),
    }
}

pub(crate) fn connect(
    json: bool,
    to: &[CliAgent],
    program: Option<PathBuf>,
    yes: bool,
) -> anyhow::Result<()> {
    let roots = roots()?;
    let server = self_command(program)?;
    let plan = plan_mcp_connect(&roots, &server, &agents(to))?;
    let header = format!("Connect Yardmaster's MCP server: {}", server.display());
    execute(json, yes, &plan, &header, Verb::Run)
}

pub(crate) fn disconnect(json: bool, from: &[CliAgent], yes: bool) -> anyhow::Result<()> {
    let plan = plan_mcp_disconnect(&roots()?, &agents(from));
    if plan.steps().is_empty() {
        if json {
            println!("{}", serde_json::to_string_pretty(&plan)?);
        } else {
            println!("No agent starts Yardmaster's MCP server.");
        }
        return Ok(());
    }
    execute(
        json,
        yes,
        &plan,
        "Disconnect Yardmaster's MCP server",
        Verb::Run,
    )
}

fn state_word(state: SelfState) -> &'static str {
    match state {
        SelfState::Connected => "connected",
        SelfState::Broken => "broken: the program is gone",
        SelfState::Taken => "another server is named yardmaster",
        SelfState::Missing => "not connected",
    }
}

pub(crate) fn status(json: bool) -> anyhow::Result<()> {
    let roots = roots()?;
    let rows = self_status(&roots);
    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    if rows.is_empty() {
        println!("No agent that takes MCP servers is installed.");
        return Ok(());
    }
    let home = Some(roots.home.as_path());
    let mut table = super::write::grid(["AGENT", "STATE", "COMMAND", "WHERE"]);
    for row in &rows {
        let tone = match row.state {
            SelfState::Connected | SelfState::Missing => None,
            SelfState::Broken | SelfState::Taken => Some(Tone::Warn),
        };
        let place = match (&row.file, &row.manual) {
            (Some(file), Some(manual)) if !row.can_remove => {
                format!("{} (remove by hand: {manual})", tilde(file, home))
            }
            (Some(file), _) => tilde(file, home),
            (None, Some(manual)) if !row.can_add => format!("add by hand: {manual}"),
            _ => String::new(),
        };
        table.add_row([
            ui::cell(&row.agent.label(), None),
            ui::cell(state_word(row.state), tone),
            ui::cell(row.command.as_deref().unwrap_or(""), None),
            ui::cell(&place, None),
        ]);
    }
    println!("{table}");
    let missing = rows
        .iter()
        .filter(|r| r.state == SelfState::Missing && r.can_add)
        .count();
    if missing > 0 {
        println!("`yardmaster mcp connect` previews adding it to the {missing} not connected.");
    }
    if rows.iter().any(|r| r.state == SelfState::Broken) {
        println!("Broken entries: `yardmaster mcp disconnect`, then `mcp connect`.");
    }
    Ok(())
}

struct ToolRow {
    name: String,
    summary: String,
    enabled: bool,
    read_only: bool,
    destructive: bool,
}

/// The tool switches after turning `enable` on and `disable` off. Unknown names are an
/// error, so a typo cannot pass silently.
fn switch_tools(
    config: &mut yardmaster_core::McpSettings,
    known: &[String],
    enable: &[String],
    disable: &[String],
) -> anyhow::Result<bool> {
    for name in enable.iter().chain(disable) {
        if !known.contains(name) {
            bail!("no tool named {name}; `yardmaster mcp tools` lists them");
        }
    }
    for name in enable {
        if disable.contains(name) {
            bail!("cannot both enable and disable `{name}`");
        }
    }
    let before = config.disabled_tools.clone();
    for name in enable {
        config.disabled_tools.remove(name);
    }
    for name in disable {
        config.disabled_tools.insert(name.clone());
    }
    Ok(config.disabled_tools != before)
}

pub(crate) fn tools(json: bool, enable: &[String], disable: &[String]) -> anyhow::Result<()> {
    let catalog = yardmaster_mcp::tool_catalog();
    let known: Vec<String> = catalog.iter().map(|t| t.name.clone()).collect();
    let mut config = Config::load()?;
    let changed = switch_tools(&mut config.mcp, &known, enable, disable)?;
    if changed {
        config.save()?;
    }
    let rows: Vec<ToolRow> = catalog
        .into_iter()
        .map(|t| ToolRow {
            enabled: config.mcp.enabled(&t.name),
            name: t.name,
            summary: t.summary,
            read_only: t.read_only,
            destructive: t.destructive,
        })
        .collect();
    if json {
        let out: Vec<serde_json::Value> = rows
            .iter()
            .map(|r| {
                serde_json::json!({
                    "name": r.name,
                    "summary": r.summary,
                    "enabled": r.enabled,
                    "read_only": r.read_only,
                    "destructive": r.destructive,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    let mut table = super::write::grid(["TOOL", "ON", "KIND", "WHAT IT DOES"]);
    for row in &rows {
        let kind = if row.destructive {
            "stops processes"
        } else if row.read_only {
            "read-only"
        } else {
            "changes state"
        };
        table.add_row([
            ui::cell(&row.name, None),
            ui::cell(
                if row.enabled { "on" } else { "off" },
                (!row.enabled).then_some(Tone::Warn),
            ),
            ui::cell(kind, row.destructive.then_some(Tone::Warn)),
            ui::cell(&row.summary, None),
        ]);
    }
    println!("{table}");
    if changed {
        println!("Saved. Agents see the change the next time they start the server.");
    } else {
        println!("Turn tools off with --disable <name,…> and on with --enable <name,…>.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_tools_refuses_unknown_names_and_reports_changes() {
        let known = vec!["kill_port".to_owned(), "list_ports".to_owned()];
        let mut mcp = yardmaster_core::McpSettings::default();
        assert!(switch_tools(&mut mcp, &known, &[], &["nope".into()]).is_err());
        assert!(mcp.disabled_tools.is_empty(), "{:?}", mcp.disabled_tools);
        assert!(switch_tools(&mut mcp, &known, &[], &["kill_port".into()]).unwrap());
        assert!(!mcp.enabled("kill_port"));
        assert!(!switch_tools(&mut mcp, &known, &[], &["kill_port".into()]).unwrap());
        assert!(switch_tools(&mut mcp, &known, &["kill_port".into()], &[]).unwrap());
        assert!(mcp.enabled("kill_port"));
        assert!(switch_tools(
            &mut mcp,
            &known,
            &["kill_port".into()],
            &["kill_port".into()]
        )
        .is_err());
        assert!(mcp.enabled("kill_port"));
    }

    #[test]
    fn a_program_named_yardmaster_mcp_is_the_standalone_server() {
        let dir = std::env::temp_dir();
        let standalone = self_command(Some(dir.join(binary_name()))).unwrap();
        assert_eq!(standalone.args, Vec::<String>::new());
        let app = self_command(Some(dir.join("yardmaster-app"))).unwrap();
        assert_eq!(app.args, vec!["--mcp".to_owned()]);
    }
}
