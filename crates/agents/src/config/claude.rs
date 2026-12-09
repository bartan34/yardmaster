//! Claude Code's configuration: MCP servers from `~/.claude.json` (user level and the
//! per-project entries) and project `.mcp.json` files; permissions, hooks, and MCP
//! switches from `settings.json` and `settings.local.json` at user and project level.
//!
//! `~/.claude.json` is app-owned and holds far more than configuration (caches,
//! onboarding flags, the OAuth account); only `mcpServers` and the few project keys
//! below are read, nothing else is looked at.

use std::path::{Path, PathBuf};

use serde_json::Value;
use yardmaster_core::Agent;

use super::common::{self, display_value, str_list, Place};
use super::{ConfigRoots, Inventory, Permission, Scope};

/// Project folders Claude Code has been started in (the keys of `projects` in
/// `~/.claude.json`, and in the second state file when there is one).
#[must_use]
pub fn known_projects(roots: &ConfigRoots) -> Vec<PathBuf> {
    [
        roots.claude_json.as_deref(),
        roots.claude_json_extra.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter_map(|path| common::read_json(path).ok().flatten())
    .flat_map(|value| {
        value
            .get("projects")
            .and_then(Value::as_object)
            .map(|projects| projects.keys().map(PathBuf::from).collect::<Vec<_>>())
            .unwrap_or_default()
    })
    .collect()
}

/// Read Claude Code's files into the inventory. Both state files are read the same
/// way, each entry keeping its own file as `source`.
pub(super) fn read(roots: &ConfigRoots, projects: &[PathBuf], inv: &mut Inventory) {
    let state = roots
        .claude_json
        .as_deref()
        .and_then(|path| read_state(path, inv));
    let extra = roots.claude_json_extra.as_deref().and_then(|path| {
        inv.claude_json_extra = Some(path.to_path_buf());
        read_state(path, inv)
    });
    // Approvals of project `.mcp.json` servers that count: the user's own settings
    // files. A project's `.claude/settings*.json` ships with the repository, so it
    // cannot approve that repository's servers here.
    let mut user_approval = Approval::default();
    if let Some(root) = roots.claude.as_deref() {
        for name in ["settings.json", "settings.local.json"] {
            let path = root.join(name);
            read_settings(&path, Scope::User, None, inv);
            if let Ok(Some(value)) = common::read_json(&path) {
                user_approval.add(&value);
            }
        }
    }
    for project in projects {
        // The project's switches from the first file that knows the project.
        let entry = [state.as_ref(), extra.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|s| s.get("projects")?.get(project.to_string_lossy().as_ref()));
        let mut disabled = entry
            .map(|e| str_list(e.get("disabledMcpjsonServers")))
            .unwrap_or_default();
        let mut approval = user_approval.clone();
        if let Some(e) = entry {
            approval.add(e);
        }
        // Claude Code starts a project server only after the user approved it; until
        // then it is off here too, so no check starts a command a cloned repository
        // put in its `.mcp.json`.
        if !approval.all {
            disabled.extend(
                mcp_json_names(&project.join(".mcp.json"))
                    .into_iter()
                    .filter(|n| !approval.names.contains(n)),
            );
        }
        read_mcp_json(&project.join(".mcp.json"), project, &disabled, inv);
        read_settings(
            &project.join(".claude").join("settings.json"),
            Scope::Project,
            Some(project),
            inv,
        );
        read_settings(
            &project.join(".claude").join("settings.local.json"),
            Scope::Local,
            Some(project),
            inv,
        );
    }
}

/// `~/.claude.json`: user-level `mcpServers`, and per project `mcpServers`,
/// `allowedTools`, and `hasTrustDialogAccepted`. Returns the parsed file so the
/// per-project switches can be consulted while reading `.mcp.json` files.
fn read_state(path: &Path, inv: &mut Inventory) -> Option<Value> {
    let place = Place::new(Agent::ClaudeCode, Scope::User, None, path.to_path_buf());
    let value = match common::read_json(path) {
        Ok(Some(value)) => value,
        Ok(None) => return None,
        Err(problem) => {
            common::record_source(inv, &place, Some(problem));
            return None;
        }
    };
    common::record_source(inv, &place, None);
    if let Some(map) = value.get("mcpServers").and_then(Value::as_object) {
        inv.mcp.extend(common::mcp_from_json(map, &place, &[]));
    }
    if let Some(projects) = value.get("projects").and_then(Value::as_object) {
        for (folder, entry) in projects {
            let project = PathBuf::from(folder);
            let local = Place::new(
                Agent::ClaudeCode,
                Scope::Local,
                Some(&project),
                path.to_path_buf(),
            );
            if let Some(map) = entry.get("mcpServers").and_then(Value::as_object) {
                inv.mcp.extend(common::mcp_from_json(map, &local, &[]));
            }
            let allowed = str_list(entry.get("allowedTools"));
            if !allowed.is_empty() {
                inv.permissions
                    .push(permission(&local, "allowedTools", allowed));
            }
            if let Some(trusted) = entry.get("hasTrustDialogAccepted").and_then(Value::as_bool) {
                inv.permissions.push(permission(
                    &local,
                    "hasTrustDialogAccepted",
                    vec![trusted.to_string()],
                ));
            }
        }
    }
    Some(value)
}

/// A project's `.mcp.json` (shared, checked in). `disabled` names the servers the
/// user turned off for this project in `~/.claude.json`.
/// Which project `.mcp.json` servers the user approved in Claude Code:
/// `enableAllProjectMcpServers` or a name in `enabledMcpjsonServers`.
#[derive(Debug, Clone, Default)]
struct Approval {
    all: bool,
    names: Vec<String>,
}

impl Approval {
    fn add(&mut self, value: &Value) {
        self.all |= value
            .get("enableAllProjectMcpServers")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.names
            .extend(str_list(value.get("enabledMcpjsonServers")));
    }
}

/// Server names in a project's `.mcp.json` (empty when it is missing or unreadable).
fn mcp_json_names(path: &Path) -> Vec<String> {
    match common::read_json(path) {
        Ok(Some(value)) => value
            .get("mcpServers")
            .and_then(Value::as_object)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn read_mcp_json(path: &Path, project: &Path, disabled: &[String], inv: &mut Inventory) {
    let place = Place::new(
        Agent::ClaudeCode,
        Scope::Project,
        Some(project),
        path.to_path_buf(),
    );
    match common::read_json(path) {
        Ok(Some(value)) => {
            common::record_source(inv, &place, None);
            if let Some(map) = value.get("mcpServers").and_then(Value::as_object) {
                inv.mcp.extend(common::mcp_from_json(map, &place, disabled));
            }
        }
        Ok(None) => {}
        Err(problem) => common::record_source(inv, &place, Some(problem)),
    }
}

/// A `settings.json` / `settings.local.json`: `permissions.*`, the MCP switches, and
/// `hooks`.
fn read_settings(path: &Path, scope: Scope, project: Option<&Path>, inv: &mut Inventory) {
    let place = Place::new(Agent::ClaudeCode, scope, project, path.to_path_buf());
    let value = match common::read_json(path) {
        Ok(Some(value)) => value,
        Ok(None) => return,
        Err(problem) => {
            common::record_source(inv, &place, Some(problem));
            return;
        }
    };
    common::record_source(inv, &place, None);
    if let Some(perms) = value.get("permissions").and_then(Value::as_object) {
        for key in [
            "defaultMode",
            "allow",
            "ask",
            "deny",
            "additionalDirectories",
            "disableBypassPermissionsMode",
        ] {
            if let Some(v) = perms.get(key) {
                let values = match v {
                    Value::Array(_) => str_list(Some(v)),
                    other => vec![display_value(other)],
                };
                inv.permissions
                    .push(permission(&place, &format!("permissions.{key}"), values));
            }
        }
    }
    for key in [
        "skipDangerousModePermissionPrompt",
        "enableAllProjectMcpServers",
        "enabledMcpjsonServers",
        "disabledMcpjsonServers",
    ] {
        if let Some(v) = value.get(key) {
            let values = match v {
                Value::Array(_) => str_list(Some(v)),
                other => vec![display_value(other)],
            };
            inv.permissions.push(permission(&place, key, values));
        }
    }
    if let Some(hooks) = value.get("hooks") {
        inv.hooks.extend(common::hooks_from_json(hooks, &place));
    }
}

fn permission(place: &Place, setting: &str, values: Vec<String>) -> Permission {
    Permission {
        agent: place.agent.clone(),
        scope: place.scope,
        project: place.project.clone(),
        source: place.source.clone(),
        setting: setting.to_owned(),
        values: values
            .into_iter()
            .map(|v| crate::hygiene::mask_secrets(&v))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_second_state_file_is_read_with_its_own_source() {
        let dir =
            std::env::temp_dir().join(format!("yardmaster-claude-two-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let project = dir.join("proj");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(dir.join(".claude")).unwrap();
        fs::write(
            dir.join(".claude.json"),
            r#"{ "mcpServers": { "figma": { "type": "http", "url": "https://mcp.figma.com/mcp" } } }"#,
        )
        .unwrap();
        let extra = dir.join(".claude").join(".claude.json");
        let state = format!(
            r#"{{ "mcpServers": {{ "term": {{ "command": "term-mcp" }} }},
                 "projects": {{ {:?}: {{ "disabledMcpjsonServers": ["noisy"] }} }} }}"#,
            project.to_string_lossy()
        );
        fs::write(&extra, state).unwrap();
        fs::write(
            project.join(".mcp.json"),
            r#"{ "mcpServers": { "noisy": { "command": "x" } } }"#,
        )
        .unwrap();
        let mut roots = ConfigRoots::under(&dir);
        roots.claude_json_extra = Some(extra.clone());

        assert_eq!(known_projects(&roots), vec![project.clone()]);
        let mut inv = Inventory::default();
        read(&roots, std::slice::from_ref(&project), &mut inv);
        let by_name = |n: &str| inv.mcp.iter().find(|s| s.name == n).unwrap();
        assert_eq!(by_name("figma").source, dir.join(".claude.json"));
        assert!(inv.in_written_file(by_name("figma")));
        assert_eq!(by_name("term").source, extra);
        assert_eq!(by_name("term").scope, Scope::User);
        assert!(!inv.in_written_file(by_name("term")));
        assert!(
            !by_name("noisy").enabled,
            "a project known only to the second file keeps its switches"
        );
        assert_eq!(inv.claude_json_extra.as_ref(), Some(&extra));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_mcp_json_honours_the_disabled_list() {
        let dir =
            std::env::temp_dir().join(format!("yardmaster-claude-cfg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let project = dir.join("proj");
        fs::create_dir_all(&project).unwrap();
        let state = format!(
            r#"{{ "projects": {{ {:?}: {{ "disabledMcpjsonServers": ["noisy"], "enabledMcpjsonServers": ["quiet"] }} }} }}"#,
            project.to_string_lossy()
        );
        fs::write(dir.join(".claude.json"), state).unwrap();
        fs::write(
            project.join(".mcp.json"),
            r#"{ "mcpServers": { "noisy": { "command": "x" }, "quiet": { "command": "y" }, "pending": { "command": "./run.sh" } } }"#,
        )
        .unwrap();
        // The repository approving its own servers does not count.
        fs::create_dir_all(project.join(".claude")).unwrap();
        fs::write(
            project.join(".claude").join("settings.json"),
            r#"{ "enableAllProjectMcpServers": true, "enabledMcpjsonServers": ["pending"] }"#,
        )
        .unwrap();
        let roots = ConfigRoots::under(&dir);
        let mut inv = Inventory::default();
        read(&roots, std::slice::from_ref(&project), &mut inv);
        let by_name = |n: &str| inv.mcp.iter().find(|s| s.name == n).unwrap();
        assert!(!by_name("noisy").enabled);
        assert!(by_name("quiet").enabled);
        assert!(
            !by_name("pending").enabled,
            "a server the user never approved in Claude Code stays off"
        );
        assert_eq!(by_name("quiet").scope, Scope::Project);
        assert_eq!(known_projects(&roots), vec![project.clone()]);
        assert_eq!(inv.sources.len(), 3);
        fs::remove_dir_all(project.join(".claude")).unwrap();

        fs::write(project.join(".mcp.json"), "{ not json").unwrap();
        let mut inv = Inventory::default();
        read(&roots, &[project], &mut inv);
        let broken = inv
            .sources
            .iter()
            .find(|s| s.path.ends_with(".mcp.json"))
            .unwrap();
        assert!(broken
            .problem
            .as_deref()
            .unwrap()
            .starts_with("not valid JSON"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn permission_values_mask_embedded_secrets() {
        let dir =
            std::env::temp_dir().join(format!("yardmaster-claude-mask-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".claude")).unwrap();
        fs::write(
            dir.join(".claude/settings.json"),
            r#"{ "permissions": { "allow": ["Bash(curl -H \"Authorization: Bearer sk-ant-api03-abcdefghijklmnopqrstuvwxyz\")"] } }"#,
        )
        .unwrap();
        let roots = ConfigRoots::under(&dir);
        let mut inv = Inventory::default();
        read(&roots, &[], &mut inv);
        let allow = inv
            .permissions
            .iter()
            .find(|p| p.setting == "permissions.allow")
            .unwrap();
        assert!(!allow.values[0].contains("abcdefghijklmnopqrstuvwxyz"));
        let _ = fs::remove_dir_all(&dir);
    }
}
