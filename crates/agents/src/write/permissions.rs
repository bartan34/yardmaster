//! Permissions: the second vendor setting Yardmaster writes itself, on the user's click.
//!
//! Neither Claude Code nor Codex has a command that changes its permission settings, so
//! this module edits them in place, and nothing else:
//!
//! - **Claude Code** `settings.json` / `settings.local.json` (user, project, and local
//!   scope): the lists `permissions.allow`, `permissions.ask`, `permissions.deny`, and
//!   `permissions.defaultMode`. `bypassPermissions` is never written; set it by hand.
//! - **Codex** `config.toml`: the top-level `approval_policy` and `sandbox_mode`.
//!   `danger-full-access` is never written; set it by hand.
//!
//! Only a file the configuration inventory found for that agent (a plain file of at most
//! 1 MiB, not a link, read without problems) is edited, and only at the byte span of the
//! one value (or by inserting that one member), so key order, comments, indentation,
//! and every other setting stay as they are. The result must parse to exactly the
//! expected document (the old one with that one value changed) or nothing is planned.
//! As for rule files ([`super::rules`]) and the status line ([`super::statusline`]),
//! the plan is a dry run with a diff; applying it re-reads the file and refuses when it
//! changed, backs it up into `rule-backups/`, writes a temporary file, renames it over
//! the original, and reads it back.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use yardmaster_core::Agent;

use super::rules::{diff_lines, DiffLine};
use super::statusline::{indent_before, object, only, top};
use super::tx;
use super::{Applied, PlanKind, Planned, WriteReport};
use crate::config::Inventory;
use crate::error::{Error, Result};

/// What `mask_secrets` puts in place of a credential.
const MASK: &str = "***";
/// The largest settings file Yardmaster edits.
const MAX_BYTES: u64 = 1024 * 1024;
/// The most rules one Claude Code list may hold after an edit.
const MAX_RULES: usize = 500;
/// The longest single rule.
const MAX_RULE_CHARS: usize = 1000;

/// Claude Code's `permissions.defaultMode` values Yardmaster writes.
pub const CLAUDE_MODES: [&str; 3] = ["default", "acceptEdits", "plan"];
/// Codex `approval_policy` values Yardmaster writes.
pub const CODEX_APPROVALS: [&str; 4] = ["untrusted", "on-failure", "on-request", "never"];
/// Codex `sandbox_mode` values Yardmaster writes.
pub const CODEX_SANDBOXES: [&str; 2] = ["read-only", "workspace-write"];

/// One permission change, as the view sends it: the setting (named as in
/// [`crate::config::Permission::setting`]) and its new value or values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionEdit {
    /// The agent whose file changes.
    pub agent: Agent,
    /// The file, as the inventory lists it.
    pub path: PathBuf,
    /// `permissions.allow`, `permissions.ask`, `permissions.deny`,
    /// `permissions.defaultMode` (Claude Code); `approval_policy`, `sandbox_mode` (Codex).
    pub setting: String,
    /// The whole new list (Claude Code lists), or one value.
    pub values: Vec<String>,
}

/// The dry run of a permission change. Built only by [`plan_permission_edit`]; applied
/// only by [`apply_permission_edit`].
#[derive(Debug, Clone, Serialize)]
pub struct PermissionPlan {
    /// The file.
    pub path: PathBuf,
    /// The setting that changes.
    pub setting: String,
    /// The value or values written.
    pub values: Vec<String>,
    /// The diff, in hunks with three lines of context.
    pub diff: Vec<DiffLine>,
    /// Lines added.
    pub added: usize,
    /// Lines removed.
    pub removed: usize,
    /// Write, nothing to do, or refused.
    pub step: Planned,
    #[serde(skip)]
    before: Vec<u8>,
    #[serde(skip)]
    after: Vec<u8>,
}

impl PermissionPlan {
    /// The step writes when applied.
    #[must_use]
    pub fn writes(&self) -> bool {
        self.step.kind == PlanKind::Write
    }
}

/// What kind of file an edit goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    ClaudeJson,
    CodexToml,
}

/// Plan one permission change. Writes nothing.
///
/// # Errors
///
/// [`Error::Settings`] when the file is not a settings file the inventory found for the
/// agent (Claude Code `settings.json` / `settings.local.json`, Codex `config.toml`), was
/// read with a problem, is a link, not a plain file, larger than 1 MiB, or unreadable;
/// or when the setting or a value is not one Yardmaster writes.
pub fn plan_permission_edit(inv: &Inventory, edit: &PermissionEdit) -> Result<PermissionPlan> {
    let format = editable(inv, edit)?;
    let values = checked_values(format, &edit.setting, &edit.values)
        .map_err(|why| settings_err(&edit.path, &why))?;
    let before = read_plain(&edit.path)?;
    // The editor's lists come from the inventory, which masks credentials, so a rule the
    // user never touched can come back as `Bearer ***`. Writing that would put the mask
    // into the user's file, so a list holding one is refused with the file named: the
    // value itself is never carried to a client, by design.
    if let Some(masked) = edit.values.iter().find(|v| v.contains(MASK)) {
        return Ok(
            build(edit, values, before.clone(), before, None).refuse(&format!(
                "a rule on this list holds a masked credential ({masked}); edit that rule in the \
             file itself, where the value is readable"
            )),
        );
    }
    let Ok(text) = std::str::from_utf8(&before) else {
        return Ok(
            build(edit, values, before.clone(), before, None).refuse("the file is not UTF-8")
        );
    };
    let result = match format {
        Format::ClaudeJson => plan_json(text, &edit.setting, &values),
        Format::CodexToml => plan_toml(text, &edit.setting, &values),
    };
    let after = match result {
        Edit::Write(after) => after,
        Edit::Same => {
            return Ok(
                build(edit, values, before.clone(), before, None).skip("already set this way")
            );
        }
        Edit::Refuse(why) => {
            return Ok(build(edit, values, before.clone(), before, None).refuse(&why));
        }
    };
    let text = text.to_owned();
    Ok(build(edit, values, before, after.into_bytes(), Some(&text)))
}

/// Apply a permission plan: re-check the file, back it up into `backups`, write the new
/// text atomically, and read it back. A plan that does not write is reported as it was
/// planned.
#[must_use]
pub fn apply_permission_edit(plan: &PermissionPlan, backups: &Path) -> WriteReport {
    let row = if plan.writes() {
        write(plan, backups)
    } else {
        plan.step.carried()
    };
    WriteReport { results: vec![row] }
}

fn write(plan: &PermissionPlan, backups: &Path) -> Applied {
    tx::replace(
        &plan.step,
        &plan.path,
        Some(&plan.before),
        &plan.after,
        backups,
        "the file",
        || read_plain(&plan.path).map(Some),
    )
}

/* --- checks ----------------------------------------------------------------------------- */

/// The file's format when it is a settings file the inventory read for `edit.agent`.
fn editable(inv: &Inventory, edit: &PermissionEdit) -> Result<Format> {
    let path = &edit.path;
    let source = inv
        .sources
        .iter()
        .find(|s| s.agent == edit.agent && s.path == *path)
        .ok_or_else(|| settings_err(path, "is not a settings file Yardmaster found"))?;
    if let Some(problem) = &source.problem {
        return Err(settings_err(
            path,
            &format!("could not be read ({problem}); fix it first"),
        ));
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    match (&edit.agent, name) {
        (Agent::ClaudeCode, "settings.json" | "settings.local.json") => Ok(Format::ClaudeJson),
        (Agent::Codex, "config.toml") => Ok(Format::CodexToml),
        _ => Err(settings_err(
            path,
            "only Claude Code's settings.json and settings.local.json and Codex's config.toml \
             can be edited here",
        )),
    }
}

/// The values to write, cleaned, or why they cannot be written.
fn checked_values(
    format: Format,
    setting: &str,
    values: &[String],
) -> std::result::Result<Vec<String>, String> {
    let one =
        |allowed: &[&str], by_hand: Option<&str>| -> std::result::Result<Vec<String>, String> {
            let [value] = values else {
                return Err(format!("{setting} takes exactly one value"));
            };
            let value = value.trim();
            if allowed.contains(&value) {
                Ok(vec![value.to_owned()])
            } else if by_hand == Some(value) {
                Err(format!(
                    "Yardmaster does not set {setting} to {value}; set it by hand if you mean it"
                ))
            } else {
                Err(format!("{setting} must be one of {}", allowed.join(", ")))
            }
        };
    match (format, setting) {
        (Format::ClaudeJson, "permissions.allow" | "permissions.ask" | "permissions.deny") => {
            rule_list(values)
        }
        (Format::ClaudeJson, "permissions.defaultMode") => {
            one(&CLAUDE_MODES, Some("bypassPermissions"))
        }
        (Format::CodexToml, "approval_policy") => one(&CODEX_APPROVALS, None),
        (Format::CodexToml, "sandbox_mode") => one(&CODEX_SANDBOXES, Some("danger-full-access")),
        _ => Err(format!("{setting} is not a setting Yardmaster edits")),
    }
}

/// A Claude Code rule list: trimmed, without blanks or duplicates (first one kept), each
/// rule a tool name with an optional `(specifier)`, on one line.
fn rule_list(values: &[String]) -> std::result::Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for raw in values {
        let rule = raw.trim();
        if rule.is_empty() || out.iter().any(|r| r == rule) {
            continue;
        }
        if rule.chars().count() > MAX_RULE_CHARS {
            return Err(format!("a rule is longer than {MAX_RULE_CHARS} characters"));
        }
        if rule.chars().any(char::is_control) {
            return Err("a rule holds a line break or control character".to_owned());
        }
        if !rule_shape(rule) {
            return Err(format!(
                "{rule} is not a rule; write a tool name, optionally with a specifier: \
                 Bash(npm run test:*), Read(./src/**), WebFetch(domain:example.com), mcp__server"
            ));
        }
        out.push(rule.to_owned());
    }
    if out.len() > MAX_RULES {
        return Err(format!("a list holds at most {MAX_RULES} rules"));
    }
    Ok(out)
}

/// `Tool` or `Tool(specifier)`: a tool name of letters, digits, `_`, `-`, `*`, starting
/// with a letter, and a specifier that closes at the end.
fn rule_shape(rule: &str) -> bool {
    let (name, rest) = match rule.find('(') {
        Some(i) => (&rule[..i], Some(&rule[i..])),
        None => (rule, None),
    };
    let name_ok = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '*'));
    let rest_ok = rest.is_none_or(|r| r.len() >= 2 && r.ends_with(')'));
    name_ok && rest_ok
}

/// The bytes of a plain file (not a link) of at most [`MAX_BYTES`].
fn read_plain(path: &Path) -> Result<Vec<u8>> {
    tx::read_plain(
        path,
        MAX_BYTES,
        Some("is gone; read the configuration again"),
        "edit that file by hand",
        settings_err,
    )
}

fn settings_err(path: &Path, why: &str) -> Error {
    Error::Settings(format!("{}: {why}", path.display()))
}

/* --- planning --------------------------------------------------------------------------- */

/// The outcome of planning a text edit.
enum Edit {
    Write(String),
    Same,
    Refuse(String),
}

const LAYOUT: &str = "the file's layout could not be edited safely; change it by hand";

/// Claude Code: set `permissions.<key>` in a JSON settings file.
fn plan_json(text: &str, setting: &str, values: &[String]) -> Edit {
    let Some(key) = setting.strip_prefix("permissions.") else {
        return Edit::Refuse(format!("{setting} is not a setting Yardmaster edits"));
    };
    let value: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return Edit::Refuse(format!("the file is not valid JSON ({e}); fix it first")),
    };
    let Some(map) = value.as_object() else {
        return Edit::Refuse("the file is not a JSON object".to_owned());
    };
    let new_value = if key == "defaultMode" {
        Value::String(values.first().cloned().unwrap_or_default())
    } else {
        Value::Array(values.iter().cloned().map(Value::String).collect())
    };
    let current = match map.get("permissions") {
        None => None,
        Some(Value::Object(perms)) => perms.get(key),
        Some(_) => return Edit::Refuse("permissions is not an object; edit it by hand".to_owned()),
    };
    if current == Some(&new_value) {
        return Edit::Same;
    }
    if current.is_none() && new_value.as_array().is_some_and(Vec::is_empty) {
        return Edit::Same;
    }
    if let Some(cur) = current {
        if key == "defaultMode" && !cur.is_string() {
            return Edit::Refuse("defaultMode is not a string; edit it by hand".to_owned());
        }
        if key != "defaultMode" && !cur.is_array() {
            return Edit::Refuse(format!("permissions.{key} is not a list; edit it by hand"));
        }
    }
    let mut expected = value.clone();
    if let Some(top) = expected.as_object_mut() {
        let perms = top
            .entry("permissions")
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Some(perms) = perms.as_object_mut() {
            perms.insert(key.to_owned(), new_value.clone());
        }
    }
    let Some(after) = set_json(text, key, &new_value) else {
        return Edit::Refuse(LAYOUT.to_owned());
    };
    match serde_json::from_str::<Value>(&after) {
        Ok(parsed) if parsed == expected => Edit::Write(after),
        _ => Edit::Refuse(LAYOUT.to_owned()),
    }
}

/// The text with `permissions.<key>` set to `value`, every other byte kept.
fn set_json(text: &str, key: &str, value: &Value) -> Option<String> {
    let (open, members, close) = top(text)?;
    // The indentation unit: the first top-level member's indent; none in a one-line file.
    let unit = members.first().and_then(|m| indent_before(text, m.start));
    let Some((_, perms)) = only(&members, "permissions") else {
        if members.iter().any(|m| m.key == "permissions") {
            return None;
        }
        // No `permissions` yet: add `"permissions": { "<key>": value }` to the top.
        let inner = unit.map(|u| format!("{u}{u}"));
        let body = format!(
            "{{{}{}: {}{}}}",
            nl(unit.is_some()),
            pad(inner.as_deref(), &json_string(key)),
            render(value, inner.as_deref(), unit),
            unit.map_or_else(String::new, |u| format!("\n{u}"))
        );
        return Some(add_member(
            text,
            open,
            &members,
            close,
            unit,
            unit.map(|_| ""),
            "permissions",
            &body,
        ));
    };
    let (inner_members, inner_close) = object(text, perms.value.0)?;
    let base = indent_before(text, perms.start);
    let inner_indent = inner_members
        .first()
        .and_then(|m| indent_before(text, m.start))
        .map(str::to_owned)
        .or_else(|| base.zip(unit).map(|(b, u)| format!("{b}{u}")));
    match only(&inner_members, key) {
        Some((_, member)) => {
            let (from, to) = member.value;
            Some(format!(
                "{}{}{}",
                &text[..from],
                render(value, inner_indent.as_deref(), unit),
                &text[to..]
            ))
        }
        None if inner_members.iter().any(|m| m.key == key) => None,
        None => {
            let rendered = render(value, inner_indent.as_deref(), unit);
            Some(add_member(
                text,
                perms.value.0,
                &inner_members,
                inner_close,
                inner_indent.as_deref().filter(|_| unit.is_some()),
                base.filter(|_| unit.is_some()),
                key,
                &rendered,
            ))
        }
    }
}

/// `text` with `"key": body` added as the last member of the object whose `{` is at
/// `open` and `}` at `close`. `indent` is the members' indentation and `outer` the
/// object's own (`None`: one line).
#[allow(clippy::too_many_arguments)] // reason: one text edit, every part named
fn add_member(
    text: &str,
    open: usize,
    members: &[super::statusline::Member],
    close: usize,
    indent: Option<&str>,
    outer: Option<&str>,
    key: &str,
    body: &str,
) -> String {
    let key = json_string(key);
    if let Some(last) = members.last() {
        let at = last.value.1;
        let member = match indent {
            Some(ind) => format!(",\n{ind}{key}: {body}"),
            None => format!(", {key}: {body}"),
        };
        return format!("{}{member}{}", &text[..at], &text[at..]);
    }
    // An empty object: `{}` or `{ }` gets a single member; in a multi-line file the
    // closing brace goes on its own line at the object's own indentation.
    let inside = match indent {
        Some(ind) => format!("\n{ind}{key}: {body}\n{}", outer.unwrap_or("")),
        None => format!("{key}: {body}"),
    };
    format!("{}{{{inside}}}{}", &text[..open], &text[close + 1..])
}

/// A value as it goes into the file: a string as JSON; a list one rule per line at
/// `indent` + `unit` (on one line when the file is on one line or the list is empty).
fn render(value: &Value, indent: Option<&str>, unit: Option<&str>) -> String {
    match value {
        Value::Array(items) if !items.is_empty() => {
            if let (Some(ind), Some(u)) = (indent, unit) {
                let lines: Vec<String> = items.iter().map(|v| format!("{ind}{u}{v}")).collect();
                format!("[\n{}\n{ind}]", lines.join(",\n"))
            } else {
                let parts: Vec<String> = items.iter().map(Value::to_string).collect();
                format!("[{}]", parts.join(", "))
            }
        }
        Value::Array(_) => "[]".to_owned(),
        other => other.to_string(),
    }
}

fn json_string(s: &str) -> String {
    Value::String(s.to_owned()).to_string()
}

fn nl(multi: bool) -> &'static str {
    if multi {
        "\n"
    } else {
        ""
    }
}

fn pad(indent: Option<&str>, s: &str) -> String {
    format!("{}{s}", indent.unwrap_or(""))
}

/// Codex: set the top-level `approval_policy` or `sandbox_mode` in `config.toml`.
fn plan_toml(text: &str, key: &str, values: &[String]) -> Edit {
    let Some(value) = values.first() else {
        return Edit::Refuse(format!("{key} takes exactly one value"));
    };
    let table: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => {
            return Edit::Refuse(format!("config.toml is not valid TOML ({e}); fix it first"))
        }
    };
    match table.get(key) {
        Some(toml::Value::String(cur)) if cur == value => return Edit::Same,
        Some(toml::Value::String(_)) | None => {}
        Some(_) => return Edit::Refuse(format!("{key} is not a string; edit it by hand")),
    }
    let mut expected = table.clone();
    expected.insert(key.to_owned(), toml::Value::String(value.clone()));
    let Some(after) = set_toml(text, key, value) else {
        return Edit::Refuse(LAYOUT.to_owned());
    };
    match after.parse::<toml::Table>() {
        Ok(parsed) if parsed == expected => Edit::Write(after),
        _ => Edit::Refuse(LAYOUT.to_owned()),
    }
}

/// Which kind of TOML multiline string is open across lines.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TomlMulti {
    Basic,
    Literal,
}

/// If `line` (ignoring `#` comments outside strings) opens a TOML multiline string
/// that is not closed on the same line, return its kind.
fn toml_opens_multiline(line: &str) -> Option<TomlMulti> {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'#' => return None,
            b'"' if b[i..].starts_with(b"\"\"\"") => {
                i += 3;
                match toml_find_closing(b, i, TomlMulti::Basic) {
                    Some(next) => i = next,
                    None => return Some(TomlMulti::Basic),
                }
            }
            b'\'' if b[i..].starts_with(b"'''") => {
                i += 3;
                match toml_find_closing(b, i, TomlMulti::Literal) {
                    Some(next) => i = next,
                    None => return Some(TomlMulti::Literal),
                }
            }
            b'"' => {
                i += 1;
                while i < b.len() {
                    match b[i] {
                        b'\\' => i += 2,
                        b'"' => {
                            i += 1;
                            break;
                        }
                        _ => i += 1,
                    }
                }
            }
            b'\'' => {
                i += 1;
                while i < b.len() && b[i] != b'\'' {
                    i += 1;
                }
                if i < b.len() {
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    None
}

/// Index right after the closing `"""` or `'''` starting at `start`, if present on this line.
fn toml_find_closing(b: &[u8], start: usize, kind: TomlMulti) -> Option<usize> {
    let mut i = start;
    match kind {
        TomlMulti::Basic => {
            while i < b.len() {
                if b[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if b[i..].starts_with(b"\"\"\"") {
                    i += 3;
                    // Up to two extra quotes may precede the closing triple quote in TOML.
                    let mut extra = 0;
                    while extra < 2 && i < b.len() && b[i] == b'"' {
                        i += 1;
                        extra += 1;
                    }
                    return Some(i);
                }
                i += 1;
            }
            None
        }
        TomlMulti::Literal => {
            while i < b.len() {
                if b[i..].starts_with(b"'''") {
                    i += 3;
                    let mut extra = 0;
                    while extra < 2 && i < b.len() && b[i] == b'\'' {
                        i += 1;
                        extra += 1;
                    }
                    return Some(i);
                }
                i += 1;
            }
            None
        }
    }
}

/// The text with the top-level `key = "value"` set: the value replaced in place (a
/// trailing comment kept), or a new line after the last top-level key (at the start
/// when there is none). Values here are plain ASCII words, so no escaping is needed.
fn set_toml(text: &str, key: &str, value: &str) -> Option<String> {
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    let quoted = format!("\"{value}\"");
    let mut offset = 0;
    let mut last_key_end: Option<usize> = None;
    let mut in_multiline: Option<TomlMulti> = None;
    for line in text.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        if let Some(kind) = in_multiline {
            if toml_find_closing(line.as_bytes(), 0, kind).is_some() {
                in_multiline = None;
                last_key_end = Some(offset);
            }
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            break;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(kind) = toml_opens_multiline(line) {
            in_multiline = Some(kind);
            continue;
        }
        last_key_end = Some(offset);
        let Some(rest) = trimmed.strip_prefix(key) else {
            continue;
        };
        let after_key = rest.trim_start_matches([' ', '\t']);
        let Some(after_eq) = after_key.strip_prefix('=') else {
            continue;
        };
        let value_rel = after_eq.len() - after_eq.trim_start_matches([' ', '\t']).len();
        let value_start = start + (line.len() - after_eq.len()) + value_rel;
        let value_end = value_start + value_span(&text[value_start..start + line.len()])?;
        return Some(format!(
            "{}{quoted}{}",
            &text[..value_start],
            &text[value_end..]
        ));
    }
    let line = format!("{key} = {quoted}\n");
    Some(match last_key_end {
        Some(at) if text[..at].ends_with('\n') => {
            format!("{}{line}{}", &text[..at], &text[at..])
        }
        Some(at) => format!("{}\n{line}{}", &text[..at], &text[at..]),
        None => format!("{line}{text}"),
    })
}

/// The length of the simple value at the start of `s` (a basic or literal string, or a
/// bare word), not counting a trailing comment or the line end.
fn value_span(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    match b.first()? {
        b'"' => {
            if s.starts_with("\"\"\"") {
                return None;
            }
            let mut i = 1;
            while i < b.len() {
                match b[i] {
                    b'\\' => i += 2,
                    b'"' => return Some(i + 1),
                    b'\n' => return None,
                    _ => i += 1,
                }
            }
            None
        }
        b'\'' => {
            if s.starts_with("'''") {
                return None;
            }
            s[1..].find('\'').map(|i| i + 2)
        }
        _ => {
            let end = s.find(['#', '\n', '\r']).unwrap_or(s.len());
            let word = s[..end].trim_end();
            (!word.is_empty()).then_some(word.len())
        }
    }
}

/* --- plan building ---------------------------------------------------------------------- */

fn build(
    edit: &PermissionEdit,
    values: Vec<String>,
    before: Vec<u8>,
    after: Vec<u8>,
    old_text: Option<&str>,
) -> PermissionPlan {
    let (diff, added, removed) = match old_text {
        Some(old) => diff_lines(old, &String::from_utf8_lossy(&after)),
        None => (Vec::new(), 0, 0),
    };
    let what = match edit.setting.as_str() {
        "permissions.allow" | "permissions.ask" | "permissions.deny" => {
            let n = values.len();
            format!(
                "set {} to {n} rule{}",
                edit.setting,
                if n == 1 { "" } else { "s" }
            )
        }
        other => format!(
            "set {other} to {}",
            values.first().map_or("", String::as_str)
        ),
    };
    let step = Planned::new(
        &edit.agent,
        &edit.setting,
        PlanKind::Write,
        format!("{what}; the file is backed up first"),
    );
    PermissionPlan {
        path: edit.path.clone(),
        setting: edit.setting.clone(),
        values,
        diff,
        added,
        removed,
        step,
        before,
        after,
    }
}

impl PermissionPlan {
    fn skip(mut self, why: &str) -> Self {
        self.step.kind = PlanKind::Skip;
        why.clone_into(&mut self.step.detail);
        self
    }

    fn refuse(mut self, why: &str) -> Self {
        self.step.kind = PlanKind::Refuse;
        why.clone_into(&mut self.step.detail);
        self
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::Outcome;
    use super::*;
    use crate::config::{Scope, Source};

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ym-perm-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn inv_with(agent: Agent, path: &Path) -> Inventory {
        let mut inv = Inventory::default();
        inv.sources.push(Source {
            agent,
            scope: Scope::User,
            project: None,
            path: path.to_path_buf(),
            bytes: 0,
            modified_ms: None,
            problem: None,
        });
        inv
    }

    fn edit(agent: Agent, path: &Path, setting: &str, values: &[&str]) -> PermissionEdit {
        PermissionEdit {
            agent,
            path: path.to_path_buf(),
            setting: setting.to_owned(),
            values: values.iter().map(|v| (*v).to_owned()).collect(),
        }
    }

    fn json_after(text: &str, setting: &str, values: &[&str]) -> Edit {
        let values: Vec<String> = values.iter().map(|v| (*v).to_owned()).collect();
        plan_json(text, setting, &values)
    }

    #[test]
    fn a_masked_rule_is_refused_instead_of_written_back() {
        let dir = tmp("masked");
        let path = dir.join("settings.json");
        let text = "{\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(curl -H Authorization: Bearer ***)\"\n    ]\n  }\n}\n";
        fs::write(&path, text).unwrap();
        let inv = inv_with(Agent::ClaudeCode, &path);
        let plan = plan_permission_edit(
            &inv,
            &edit(
                Agent::ClaudeCode,
                &path,
                "permissions.allow",
                &["Bash(curl -H Authorization: Bearer ***)", "Read"],
            ),
        )
        .expect("a plan");
        assert!(!plan.writes(), "a masked rule must never be written back");
        let refused = format!("{:?}", plan.step);
        assert!(refused.contains("masked credential"), "{refused}");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            text,
            "the file is untouched"
        );

        // Dropping the masked rule and writing a clean one is allowed: nothing masked is
        // written, and the file the user edits by hand is the one that held it.
        let plan = plan_permission_edit(
            &inv,
            &edit(Agent::ClaudeCode, &path, "permissions.allow", &["Read"]),
        )
        .expect("a plan");
        assert!(plan.writes(), "{plan:?}");
        assert!(!String::from_utf8_lossy(&plan.after).contains("***"));
    }

    #[test]
    fn replaces_a_claude_list_in_place_keeping_everything_else() {
        let text = "{\n  \"model\": \"opus\",\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls)\"\n    ],\n    \"deny\": []\n  },\n  \"theme\": \"dark\"\n}\n";
        let Edit::Write(after) =
            json_after(text, "permissions.allow", &["Bash(ls)", "Read(./src/**)"])
        else {
            panic!("expected a write");
        };
        assert_eq!(
            after,
            "{\n  \"model\": \"opus\",\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls)\",\n      \"Read(./src/**)\"\n    ],\n    \"deny\": []\n  },\n  \"theme\": \"dark\"\n}\n"
        );
    }

    #[test]
    fn adds_a_missing_list_and_a_missing_permissions_object() {
        let text = "{\n  \"permissions\": {\n    \"allow\": []\n  }\n}\n";
        let Edit::Write(after) = json_after(text, "permissions.deny", &["Bash(rm:*)"]) else {
            panic!("expected a write");
        };
        let v: Value = serde_json::from_str(&after).unwrap();
        assert_eq!(v["permissions"]["deny"][0], "Bash(rm:*)");
        assert!(after.contains("\n    \"deny\": [\n      \"Bash(rm:*)\"\n    ]"));

        let text = "{\n  \"model\": \"opus\"\n}\n";
        let Edit::Write(after) = json_after(text, "permissions.defaultMode", &["plan"]) else {
            panic!("expected a write");
        };
        let v: Value = serde_json::from_str(&after).unwrap();
        assert_eq!(v["permissions"]["defaultMode"], "plan");
        assert_eq!(v["model"], "opus");

        let text = "{}";
        let Edit::Write(after) = json_after(text, "permissions.allow", &["Read"]) else {
            panic!("expected a write");
        };
        let v: Value = serde_json::from_str(&after).unwrap();
        assert_eq!(v["permissions"]["allow"][0], "Read");
    }

    #[test]
    fn shapes_of_inserted_members() {
        let Edit::Write(a) = json_after(
            "{\n  \"model\": \"opus\"\n}\n",
            "permissions.allow",
            &["Read", "Grep"],
        ) else {
            panic!()
        };
        assert_eq!(a, "{\n  \"model\": \"opus\",\n  \"permissions\": {\n    \"allow\": [\n      \"Read\",\n      \"Grep\"\n    ]\n  }\n}\n");
        let Edit::Write(b) = json_after(
            "{\n  \"permissions\": {}\n}\n",
            "permissions.defaultMode",
            &["plan"],
        ) else {
            panic!()
        };
        assert_eq!(
            b,
            "{\n  \"permissions\": {\n    \"defaultMode\": \"plan\"\n  }\n}\n"
        );
        let Edit::Write(c) = json_after("{}\n", "permissions.allow", &["Read"]) else {
            panic!()
        };
        assert_eq!(c, "{\"permissions\": {\"allow\": [\"Read\"]}}\n");
    }

    #[test]
    fn an_empty_permissions_object_gets_its_first_member() {
        let text = "{\n  \"permissions\": {}\n}\n";
        let Edit::Write(after) = json_after(text, "permissions.ask", &["Bash(git push:*)"]) else {
            panic!("expected a write");
        };
        let v: Value = serde_json::from_str(&after).unwrap();
        assert_eq!(v["permissions"]["ask"][0], "Bash(git push:*)");
    }

    #[test]
    fn the_same_value_and_odd_shapes_write_nothing() {
        let text = "{\"permissions\":{\"allow\":[\"Read\"]}}";
        assert!(matches!(
            json_after(text, "permissions.allow", &["Read"]),
            Edit::Same
        ));
        assert!(matches!(
            json_after("{}", "permissions.deny", &[]),
            Edit::Same
        ));
        let odd = "{\"permissions\": []}";
        assert!(matches!(
            json_after(odd, "permissions.allow", &["Read"]),
            Edit::Refuse(_)
        ));
        let dup = "{\"permissions\": {\"allow\": [], \"allow\": []}}";
        assert!(matches!(
            json_after(dup, "permissions.allow", &["Read"]),
            Edit::Refuse(_)
        ));
        assert!(matches!(
            json_after("not json", "permissions.allow", &["Read"]),
            Edit::Refuse(_)
        ));
    }

    #[test]
    fn a_one_line_file_stays_on_one_line() {
        let text = "{\"permissions\":{\"allow\":[\"Read\"]}}";
        let Edit::Write(after) = json_after(text, "permissions.allow", &["Read", "Grep"]) else {
            panic!("expected a write");
        };
        assert_eq!(after, "{\"permissions\":{\"allow\":[\"Read\", \"Grep\"]}}");
    }

    #[test]
    fn rules_are_cleaned_and_checked() {
        let v = |xs: &[&str]| xs.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            rule_list(&v(&[
                " Bash(ls) ",
                "",
                "Bash(ls)",
                "mcp__github",
                "WebFetch(domain:a.b)"
            ]))
            .unwrap(),
            v(&["Bash(ls)", "mcp__github", "WebFetch(domain:a.b)"])
        );
        assert!(rule_list(&v(&["Bash(ls"])).is_err());
        assert!(rule_list(&v(&["rm -rf /"])).is_err());
        assert!(rule_list(&v(&["Bash(a\nb)"])).is_err());
        assert!(checked_values(
            Format::ClaudeJson,
            "permissions.defaultMode",
            &v(&["bypassPermissions"])
        )
        .is_err());
        assert!(checked_values(
            Format::ClaudeJson,
            "permissions.defaultMode",
            &v(&["plan", "default"])
        )
        .is_err());
        assert!(checked_values(
            Format::CodexToml,
            "sandbox_mode",
            &v(&["danger-full-access"])
        )
        .is_err());
        assert!(checked_values(Format::CodexToml, "approval_policy", &v(&["never"])).is_ok());
        assert!(checked_values(Format::ClaudeJson, "statusLine", &v(&["x"])).is_err());
        assert!(checked_values(Format::CodexToml, "permissions.allow", &v(&["Read"])).is_err());
    }

    #[test]
    fn codex_values_change_in_place_or_are_added_before_the_first_table() {
        let text = "# my config\nmodel = \"gpt-5\"\napproval_policy = \"untrusted\" # careful\n\n[mcp_servers.x]\ncommand = \"y\"\n";
        let Edit::Write(after) = plan_toml(text, "approval_policy", &["on-request".to_owned()])
        else {
            panic!("expected a write");
        };
        assert_eq!(
            after,
            "# my config\nmodel = \"gpt-5\"\napproval_policy = \"on-request\" # careful\n\n[mcp_servers.x]\ncommand = \"y\"\n"
        );
        let Edit::Write(after) = plan_toml(text, "sandbox_mode", &["read-only".to_owned()]) else {
            panic!("expected a write");
        };
        assert_eq!(
            after,
            "# my config\nmodel = \"gpt-5\"\napproval_policy = \"untrusted\" # careful\nsandbox_mode = \"read-only\"\n\n[mcp_servers.x]\ncommand = \"y\"\n"
        );
        // A key with the same name inside a table is not the top-level one.
        let text = "[profiles.a]\nsandbox_mode = \"read-only\"\n";
        let Edit::Write(after) = plan_toml(text, "sandbox_mode", &["workspace-write".to_owned()])
        else {
            panic!("expected a write");
        };
        let t: toml::Table = after.parse().unwrap();
        assert_eq!(t["sandbox_mode"].as_str(), Some("workspace-write"));
        assert_eq!(
            t["profiles"]["a"]["sandbox_mode"].as_str(),
            Some("read-only")
        );
        assert!(matches!(
            plan_toml(
                "approval_policy = \"never\"\n",
                "approval_policy",
                &["never".to_owned()]
            ),
            Edit::Same
        ));
        assert!(matches!(
            plan_toml(
                "approval_policy = 3\n",
                "approval_policy",
                &["never".to_owned()]
            ),
            Edit::Refuse(_)
        ));
    }

    #[test]
    fn codex_toml_handles_comments_with_triple_quotes_and_multiline_strings() {
        let text = "# comment with \"\"\" triple quotes\nmodel = \"gpt-5\" # inline '''\nprompt = \"\"\"\nline one\n[not_a_table]\napproval_policy = \"fake\"\n\"\"\"\n\n[mcp_servers.x]\ncommand = \"y\"\n";
        let Edit::Write(after) = plan_toml(text, "approval_policy", &["on-request".to_owned()])
        else {
            panic!("expected a write");
        };
        let parsed: toml::Table = after.parse().unwrap();
        assert_eq!(parsed["approval_policy"].as_str(), Some("on-request"));
        assert!(parsed["prompt"]
            .as_str()
            .unwrap()
            .contains("approval_policy = \"fake\""));
        assert_eq!(parsed["mcp_servers"]["x"]["command"].as_str(), Some("y"));
        assert!(after.contains("\"\"\"\napproval_policy = \"on-request\"\n"));
    }

    #[test]
    fn only_settings_files_the_inventory_found_are_planned() {
        let dir = tmp("found");
        let path = dir.join("settings.json");
        fs::write(&path, "{}\n").unwrap();
        let e = edit(Agent::ClaudeCode, &path, "permissions.allow", &["Read"]);
        assert!(plan_permission_edit(&Inventory::default(), &e).is_err());
        assert!(plan_permission_edit(&inv_with(Agent::Codex, &path), &e).is_err());
        let other = dir.join("other.json");
        fs::write(&other, "{}\n").unwrap();
        let e2 = edit(Agent::ClaudeCode, &other, "permissions.allow", &["Read"]);
        assert!(plan_permission_edit(&inv_with(Agent::ClaudeCode, &other), &e2).is_err());
        let mut inv = inv_with(Agent::ClaudeCode, &path);
        inv.sources[0].problem = Some("bad".into());
        assert!(plan_permission_edit(&inv, &e).is_err());
        assert!(
            plan_permission_edit(&inv_with(Agent::ClaudeCode, &path), &e)
                .unwrap()
                .writes()
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_refused() {
        let dir = tmp("link");
        let real = dir.join("real.json");
        fs::write(&real, "{}\n").unwrap();
        let path = dir.join("settings.json");
        std::os::unix::fs::symlink(&real, &path).unwrap();
        let e = edit(Agent::ClaudeCode, &path, "permissions.allow", &["Read"]);
        assert!(plan_permission_edit(&inv_with(Agent::ClaudeCode, &path), &e).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn apply_backs_up_writes_reads_back_and_refuses_a_changed_file() {
        let dir = tmp("apply");
        let backups = dir.join("backups");
        let path = dir.join("config.toml");
        fs::write(&path, "model = \"gpt-5\"\n").unwrap();
        let inv = inv_with(Agent::Codex, &path);
        let e = edit(Agent::Codex, &path, "approval_policy", &["on-request"]);
        let plan = plan_permission_edit(&inv, &e).unwrap();
        assert!(plan.writes());
        assert_eq!(plan.added, 1);
        let report = apply_permission_edit(&plan, &backups);
        assert_eq!(
            report.results[0].outcome,
            Outcome::Done,
            "{:?}",
            report.results
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "model = \"gpt-5\"\napproval_policy = \"on-request\"\n"
        );
        let saved: Vec<_> = fs::read_dir(&backups).unwrap().collect();
        assert_eq!(saved.len(), 1);
        // The same plan again: the file changed since, so it is refused.
        let again = apply_permission_edit(&plan, &backups);
        assert_eq!(again.results[0].outcome, Outcome::Refused);
        // A skip plan is reported as planned and writes nothing.
        let same = plan_permission_edit(&inv, &e).unwrap();
        assert!(!same.writes());
        assert_eq!(
            apply_permission_edit(&same, &backups).results[0].outcome,
            Outcome::Skipped
        );
        let _ = fs::remove_dir_all(dir);
    }
}
