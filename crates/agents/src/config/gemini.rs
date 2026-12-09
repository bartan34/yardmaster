//! Gemini CLI: `settings.json` in `~/.gemini` and in `<project>/.gemini`: MCP servers,
//! hooks, and the settings that loosen confirmation or sandboxing. The same reader
//! serves Qwen Code (see `qwen`). Antigravity's files under `~/.gemini/antigravity`
//! belong to `antigravity`, never to this module.

use std::path::{Path, PathBuf};

use serde_json::Value;
use yardmaster_core::Agent;

use super::common::{self, Place};
use super::{ConfigRoots, Inventory, Permission, Scope};

/// Project folders this agent lists in its own configuration (Gemini CLI keeps none
/// in its settings).
#[must_use]
pub fn known_projects(_roots: &ConfigRoots) -> Vec<PathBuf> {
    Vec::new()
}

/// Read this agent's files into the inventory.
pub(super) fn read(roots: &ConfigRoots, projects: &[PathBuf], inv: &mut Inventory) {
    if let Some(root) = &roots.gemini {
        read_settings(
            &root.join("settings.json"),
            &Agent::GeminiCli,
            Scope::User,
            None,
            inv,
        );
    }
    for project in projects {
        read_settings(
            &project.join(".gemini").join("settings.json"),
            &Agent::GeminiCli,
            Scope::Project,
            Some(project),
            inv,
        );
    }
}

/// One Gemini-format `settings.json` (also Qwen Code's, a fork with the same keys),
/// attributed to `agent`.
pub(super) fn read_settings(
    path: &Path,
    agent: &Agent,
    scope: Scope,
    project: Option<&Path>,
    inv: &mut Inventory,
) {
    let place = Place::new(agent.clone(), scope, project, path.to_path_buf());
    let json = match common::read_json(path) {
        Ok(None) => return,
        Ok(Some(json)) => json,
        Err(problem) => {
            common::record_source(inv, &place, Some(problem));
            return;
        }
    };
    common::record_source(inv, &place, None);

    if let Some(map) = json.get("mcpServers").and_then(Value::as_object) {
        inv.mcp.extend(common::mcp_from_json(map, &place, &[]));
        for (name, entry) in map {
            if entry.get("trust").and_then(Value::as_bool) == Some(true) {
                push(
                    inv,
                    agent,
                    &place,
                    format!("mcpServers.{name}.trust"),
                    vec!["true".into()],
                );
            }
        }
    }
    if let Some(hooks) = json.get("hooks") {
        inv.hooks.extend(common::hooks_from_json(hooks, &place));
    }

    let at = |path: &[&str]| path.iter().try_fold(&json, |v, k| v.get(*k));
    let scalar = |v: Option<&Value>| v.map(|v| vec![common::display_value(v)]);
    let list = |v: Option<&Value>| v.and_then(Value::as_array).map(|_| common::str_list(v));
    let rows = [
        ("tools.sandbox", scalar(at(&["tools", "sandbox"]))),
        (
            "autoAccept",
            scalar(at(&["tools", "autoAccept"]).or_else(|| json.get("autoAccept"))),
        ),
        ("mcp.allowed", list(at(&["mcp", "allowed"]))),
        ("mcp.excluded", list(at(&["mcp", "excluded"]))),
        (
            "security.folderTrust.enabled",
            scalar(at(&["security", "folderTrust", "enabled"])),
        ),
    ];
    for (setting, values) in rows {
        if let Some(values) = values {
            push(inv, agent, &place, setting.to_owned(), values);
        }
    }
}

fn push(inv: &mut Inventory, agent: &Agent, place: &Place, setting: String, values: Vec<String>) {
    inv.permissions.push(Permission {
        agent: agent.clone(),
        scope: place.scope,
        project: place.project.clone(),
        source: place.source.clone(),
        setting,
        values: values
            .into_iter()
            .map(|v| crate::hygiene::mask_secrets(&v))
            .collect(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn permission_values_mask_embedded_secrets() {
        let dir =
            std::env::temp_dir().join(format!("yardmaster-gemini-mask-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".gemini")).unwrap();
        fs::write(
            dir.join(".gemini/settings.json"),
            r#"{ "mcp": { "allowed": ["ghp_AbCdEfGhIjKlMnOpQrStUvWxYz0123456789"] } }"#,
        )
        .unwrap();
        let roots = ConfigRoots::under(&dir);
        let mut inv = Inventory::default();
        read(&roots, &[], &mut inv);
        let allowed = inv
            .permissions
            .iter()
            .find(|p| p.setting == "mcp.allowed")
            .unwrap();
        assert!(!allowed.values[0].contains("AbCdEfGhIjKlMnOpQrStUvWxYz0123456789"));
        let _ = fs::remove_dir_all(&dir);
    }
}
