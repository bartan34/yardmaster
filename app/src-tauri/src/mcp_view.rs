//! The "Yardmaster MCP" panel of Config → MCP: connect Yardmaster's own MCP server to
//! the agents on this machine, disconnect it, turn individual tools on or off, and start
//! the server once to see that it answers.
//!
//! Every change to an agent goes through `yardmaster_agents::write` (a dry run kept in
//! [`PendingWrite`], applied by `apply_write`); the tool switches are the one config
//! file's `mcp.disabled_tools`, read by the MCP server when an agent starts it. This
//! module only makes the labels the view shows.

// Tauri's command macro requires `State` and `AppHandle` arguments by value.
#![allow(clippy::needless_pass_by_value)]

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, State};
use yardmaster_agents::health::{self, CheckOptions, HealthOutcome};
use yardmaster_agents::write::{
    plan_mcp_connect as plan_connect, plan_mcp_disconnect as plan_disconnect, SelfCommand,
    SelfConnection, SelfState,
};
use yardmaster_agents::ConfigRoots;
use yardmaster_core::config::McpSettings;
use yardmaster_core::Agent;
use yardmaster_mcp::{tool_catalog, ToolInfo};

use crate::health_view;
use crate::poller::Shared;
use crate::sessions::tilde;
use crate::util::blocking;
use crate::write_view::{self, PendingWrite, WritePlan, WritePreview};

/// The binary agents are pointed at: the AppImage file on Linux when the app runs from
/// one (its temporary mount goes away), otherwise this executable, in MCP mode.
///
/// # Errors
///
/// Returns a message when the path of the running executable is unknown.
pub fn self_command() -> Result<SelfCommand, String> {
    let appimage = if cfg!(target_os = "linux") {
        std::env::var_os("APPIMAGE")
    } else {
        None
    };
    pick_exe(appimage, std::env::current_exe).map(SelfCommand::app)
}

/// `appimage` when it is an absolute path, otherwise what `current` finds.
fn pick_exe(
    appimage: Option<OsString>,
    current: impl FnOnce() -> io::Result<PathBuf>,
) -> Result<PathBuf, String> {
    if let Some(path) = appimage.map(PathBuf::from) {
        if path.is_absolute() {
            return Ok(path);
        }
    }
    current().map_err(|e| format!("the path of this app is not known: {e}"))
}

/// Everything the panel shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpOverview {
    /// The command line agents will run, shown.
    pub command: String,
    /// Why agents cannot be pointed at it; connecting is off while this is set.
    pub problem: Option<String>,
    /// The JSON an agent without an add command takes by hand.
    pub snippet: String,
    /// One row per installed agent.
    pub agents: Vec<McpAgentRow>,
    /// Every tool the server offers.
    pub tools: Vec<McpToolRow>,
}

/// One installed agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpAgentRow {
    /// `Claude Code`.
    pub agent: String,
    /// The serde id, to pass back to the plan commands.
    pub agent_id: Agent,
    /// For the dot.
    pub state: SelfState,
    /// `Connected`, `Not connected`, …
    pub label: &'static str,
    /// The entry's command line, when there is one.
    pub command: Option<String>,
    /// Tilde path of the file the entry is in.
    pub file: Option<String>,
    /// Yardmaster can add it with the agent's own `mcp add`.
    pub can_add: bool,
    /// Yardmaster can remove it with the agent's own `mcp remove`.
    pub can_remove: bool,
    /// Where to add or remove it by hand, for what the agent has no command for.
    pub manual: Option<String>,
}

/// One tool of the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpToolRow {
    /// As agents call it.
    pub name: String,
    /// The first sentence of its description.
    pub summary: String,
    /// It only reads.
    pub read_only: bool,
    /// It can stop a process or otherwise destroy something.
    pub destructive: bool,
    /// The server offers it the next time an agent starts it.
    pub enabled: bool,
}

/// What the Test button shows.
#[derive(Debug, Clone, Serialize)]
pub struct McpTestResult {
    /// The verdict, for the dot.
    pub outcome: HealthOutcome,
    /// `ok`, `failed`, `timed out`, …
    pub label: &'static str,
    /// `ok · 15 tools · 340 ms · yardmaster 0.1.0`.
    pub summary: String,
    /// How many tools it listed.
    pub tool_count: usize,
    /// `yardmaster 0.1.0`, when it answered.
    pub server: Option<String>,
    /// `340 ms`.
    pub elapsed: String,
    /// The library's sentence.
    pub detail: String,
}

fn state_label(state: SelfState) -> &'static str {
    match state {
        SelfState::Connected => "Connected",
        SelfState::Broken => "Broken: the program it starts is gone",
        SelfState::Taken => "Another server already uses the name yardmaster",
        SelfState::Missing => "Not connected",
    }
}

/// The agent rows, labelled.
#[must_use]
pub fn agent_rows(status: &[SelfConnection], home: Option<&Path>) -> Vec<McpAgentRow> {
    status
        .iter()
        .map(|c| McpAgentRow {
            agent: c.agent.label(),
            agent_id: c.agent.clone(),
            state: c.state,
            label: state_label(c.state),
            command: c.command.clone(),
            file: c.file.as_deref().map(|f| tilde(f, home)),
            can_add: c.can_add,
            can_remove: c.can_remove,
            manual: c.manual.clone(),
        })
        .collect()
}

/// The tool rows: every tool in the catalog, on unless the config turned it off.
#[must_use]
pub fn tool_rows(catalog: Vec<ToolInfo>, settings: &McpSettings) -> Vec<McpToolRow> {
    catalog
        .into_iter()
        .map(|t| McpToolRow {
            enabled: settings.enabled(&t.name),
            name: t.name,
            summary: t.summary,
            read_only: t.read_only,
            destructive: t.destructive,
        })
        .collect()
}

/// The entry an agent takes by hand: `{"mcpServers":{"yardmaster":{"command":…,"args":["--mcp"]}}}`.
#[must_use]
pub fn config_snippet(server: &SelfCommand) -> String {
    let mut entry = serde_json::json!({ "command": server.program.to_string_lossy() });
    entry["args"] = serde_json::json!(server.args);
    let doc = serde_json::json!({ "mcpServers": { "yardmaster": entry } });
    serde_json::to_string_pretty(&doc).unwrap_or_default()
}

/// Turn `tool` on or off in `settings`.
///
/// # Errors
///
/// Returns a message when no tool has that name.
pub fn set_tool(
    settings: &mut McpSettings,
    known: &[ToolInfo],
    tool: &str,
    enabled: bool,
) -> Result<(), String> {
    if !known.iter().any(|t| t.name == tool) {
        return Err(format!("the server has no tool named {tool}"));
    }
    if enabled {
        settings.disabled_tools.remove(tool);
    } else {
        settings.disabled_tools.insert(tool.to_owned());
    }
    Ok(())
}

/// `Connect Yardmaster to Claude Code`, `… to 3 agents`, `… to your agents`.
#[must_use]
pub fn title(verb: &str, to: &[Agent]) -> String {
    let prep = if verb == "Connect" { "to" } else { "from" };
    match to {
        [] => format!("{verb} Yardmaster {prep} your agents"),
        [one] => format!("{verb} Yardmaster {prep} {}", one.label()),
        many => format!("{verb} Yardmaster {prep} {} agents", many.len()),
    }
}

fn roots() -> Result<ConfigRoots, String> {
    ConfigRoots::detect().ok_or_else(|| "no home directory known".to_owned())
}

/// The command agents will run, every installed agent's state, and the tool list.
/// Reads files only.
///
/// # Errors
///
/// Returns a message when no home directory or executable path is known, or the task
/// fails.
#[tauri::command]
pub async fn get_mcp_overview(shared: State<'_, Arc<Shared>>) -> Result<McpOverview, String> {
    let settings = shared.config().mcp;
    blocking(move || {
        let server = self_command()?;
        let roots = roots()?;
        let home = yardmaster_agents::paths::home();
        Ok(McpOverview {
            command: server.display(),
            problem: server.problem(),
            snippet: config_snippet(&server),
            agents: agent_rows(
                &yardmaster_agents::write::self_status(&roots),
                home.as_deref(),
            ),
            tools: tool_rows(tool_catalog(), &settings),
        })
    })
    .await
}

/// The dry run of adding Yardmaster's server to the agents in `to` (every installed
/// agent without it when empty), each through its own `mcp add`. Writes nothing; keeps
/// the plan so `apply_write` runs exactly what was shown.
///
/// # Errors
///
/// Returns a message when agents cannot be pointed at this binary, no home directory is
/// known, or the task fails.
#[tauri::command]
pub async fn plan_mcp_connect(
    pending: State<'_, PendingWrite>,
    to: Vec<Agent>,
) -> Result<WritePreview, String> {
    let shown_to = to.clone();
    let plan =
        blocking(move || plan_connect(&roots()?, &self_command()?, &to).map_err(|e| e.to_string()))
            .await?;
    let plan_id = write_view::next_plan_id();
    let shown = write_view::preview(plan_id, &title("Connect", &shown_to), plan.steps());
    pending.store(plan_id, WritePlan::Mcp(Box::new(plan)));
    Ok(shown)
}

/// The dry run of removing Yardmaster's server from the agents in `to` (every agent that
/// has it when empty), each through its own `mcp remove`; only entries that start
/// Yardmaster are touched. Writes nothing; keeps the plan so `apply_write` runs exactly
/// what was shown.
///
/// # Errors
///
/// Returns a message when no home directory is known or the task fails.
#[tauri::command]
pub async fn plan_mcp_disconnect(
    pending: State<'_, PendingWrite>,
    to: Vec<Agent>,
) -> Result<WritePreview, String> {
    let shown_to = to.clone();
    let plan = blocking(move || Ok(plan_disconnect(&roots()?, &to))).await?;
    let plan_id = write_view::next_plan_id();
    let shown = write_view::preview(plan_id, &title("Disconnect", &shown_to), plan.steps());
    pending.store(plan_id, WritePlan::McpDisconnect(Box::new(plan)));
    Ok(shown)
}

/// Turn one tool of Yardmaster's MCP server on or off in the config file. The server
/// reads it when an agent starts it, so a running one keeps its tools until then.
///
/// # Errors
///
/// Returns a message when no tool has that name or the config cannot be saved.
#[tauri::command]
pub async fn set_mcp_tool_enabled(
    app: AppHandle,
    shared: State<'_, Arc<Shared>>,
    tool: String,
    enabled: bool,
) -> Result<Vec<McpToolRow>, String> {
    let shared = Arc::clone(shared.inner());
    blocking(move || {
        let catalog = tool_catalog();
        shared.try_update_config(&app, |c| set_tool(&mut c.mcp, &catalog, &tool, enabled))?;
        Ok(tool_rows(catalog, &shared.config().mcp))
    })
    .await
}

/// Start the server once (this app's binary with `--mcp`), ask for its tools, stop it.
/// Runs only on a click; at most 10 s.
///
/// # Errors
///
/// Returns a message when this app's path or the home directory is not known, or the
/// task fails.
#[tauri::command]
pub async fn test_mcp_server() -> Result<McpTestResult, String> {
    blocking(move || {
        let server = self_command()?;
        let home = yardmaster_agents::paths::home();
        let opts = CheckOptions::new(roots()?.home);
        let check = health::check_server(&server.entry(), &opts);
        let row = health_view::row("yardmaster", &check, home.as_deref());
        Ok(McpTestResult {
            outcome: row.outcome,
            label: row.label,
            summary: row.summary,
            tool_count: row.tools.len(),
            server: row.server,
            elapsed: row.elapsed,
            detail: row.detail,
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str, destructive: bool) -> ToolInfo {
        ToolInfo {
            name: name.to_owned(),
            summary: format!("{name} does a thing."),
            read_only: !destructive,
            destructive,
        }
    }

    // AppImage is Linux only, and `/home/...` has no drive letter on Windows.
    #[cfg(unix)]
    #[test]
    fn appimage_wins_only_when_absolute() {
        let current = || Ok(PathBuf::from("/mnt/.mount_x/app"));
        assert_eq!(
            pick_exe(Some("/home/me/Y.AppImage".into()), current).unwrap(),
            PathBuf::from("/home/me/Y.AppImage")
        );
        assert_eq!(
            pick_exe(Some("Y.AppImage".into()), current).unwrap(),
            PathBuf::from("/mnt/.mount_x/app")
        );
        assert_eq!(
            pick_exe(None, current).unwrap(),
            PathBuf::from("/mnt/.mount_x/app")
        );
        let err = pick_exe(None, || Err(io::Error::other("nope"))).unwrap_err();
        assert!(err.contains("nope"), "{err}");
    }

    #[test]
    fn tools_follow_the_config() {
        let known = [info("whois", false), info("kill_port", true)];
        let mut settings = McpSettings::default();
        assert!(tool_rows(known.to_vec(), &settings)
            .iter()
            .all(|t| t.enabled));
        set_tool(&mut settings, &known, "kill_port", false).unwrap();
        let rows = tool_rows(known.to_vec(), &settings);
        assert!(rows[0].enabled);
        assert!(!rows[1].enabled && rows[1].destructive);
        set_tool(&mut settings, &known, "kill_port", true).unwrap();
        assert!(
            settings.disabled_tools.is_empty(),
            "{:?}",
            settings.disabled_tools
        );
        let err = set_tool(&mut settings, &known, "nope", false).unwrap_err();
        assert!(err.contains("nope"), "{err}");
        assert!(
            settings.disabled_tools.is_empty(),
            "unknown names are refused"
        );
    }

    #[test]
    fn the_real_catalog_has_kill_port_to_switch_off() {
        let known = tool_catalog();
        let mut settings = McpSettings::default();
        set_tool(&mut settings, &known, "kill_port", false).unwrap();
        let rows = tool_rows(known, &settings);
        assert!(rows
            .iter()
            .any(|t| t.name == "kill_port" && !t.enabled && t.destructive));
    }

    #[test]
    fn titles_name_the_agents() {
        assert_eq!(title("Connect", &[]), "Connect Yardmaster to your agents");
        assert_eq!(
            title("Connect", &[Agent::ClaudeCode]),
            "Connect Yardmaster to Claude Code"
        );
        assert_eq!(
            title("Disconnect", &[Agent::Codex, Agent::GeminiCli]),
            "Disconnect Yardmaster from 2 agents"
        );
    }

    #[test]
    fn rows_are_labelled() {
        let status = [
            SelfConnection {
                agent: Agent::ClaudeCode,
                state: SelfState::Connected,
                name: Some("yardmaster".into()),
                command: Some("/Applications/Y --mcp".into()),
                file: Some(PathBuf::from("/Users/me/.claude.json")),
                can_add: true,
                can_remove: true,
                manual: None,
            },
            SelfConnection {
                agent: Agent::Cursor,
                state: SelfState::Missing,
                name: None,
                command: None,
                file: None,
                can_add: false,
                can_remove: false,
                manual: Some("Cursor Settings → MCP".into()),
            },
        ];
        let rows = agent_rows(&status, Some(Path::new("/Users/me")));
        assert_eq!(rows[0].label, "Connected");
        assert_eq!(rows[0].file.as_deref(), Some("~/.claude.json"));
        assert_eq!(rows[1].label, "Not connected");
        assert!(!rows[1].can_add && !rows[1].can_remove);
        assert_eq!(rows[1].manual.as_deref(), Some("Cursor Settings → MCP"));
        let json = serde_json::to_value(&rows[0]).unwrap();
        assert_eq!(json["state"], "connected");
        assert_eq!(json["agent_id"], "claude-code");
    }

    #[test]
    fn the_snippet_is_the_entry_an_agent_takes() {
        let server = SelfCommand::app(PathBuf::from("/Applications/Yardmaster"));
        let value: serde_json::Value = serde_json::from_str(&config_snippet(&server)).unwrap();
        assert_eq!(
            value["mcpServers"]["yardmaster"]["command"],
            "/Applications/Yardmaster"
        );
        assert_eq!(value["mcpServers"]["yardmaster"]["args"][0], "--mcp");
    }
}
