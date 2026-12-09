//! Claude Code's status line: the one vendor setting Yardmaster writes itself.
//!
//! Claude Code hands its plan limits only to the `statusLine` command, and has no CLI
//! command that sets it, so this module edits `statusLine.command` in Claude Code's
//! user `settings.json` (`$CLAUDE_CONFIG_DIR` or `~/.claude`) on the user's click. It
//! touches nothing else in the file:
//!
//! - **No status line yet**: `statusLine` is added with the relay as its command
//!   (`'<app>' limits relay --print`, which shows `5h 13% · 7d 12%`).
//! - **A status line already**: its command is kept, verbatim, inside a wrapper that
//!   first hands the same input to the relay (silently) and then runs the user's
//!   command, so the status line looks exactly as before.
//! - **Undo** puts the user's command back, or removes the `statusLine` Yardmaster
//!   added. A relay the user added by hand is left alone.
//!
//! The file is changed as text, at the byte span of that one value (or one member), so
//! key order, indentation, and every other setting stay as they are; the result must
//! parse to exactly the expected JSON or nothing is planned. As for rule files
//! ([`super::rules`]), the plan is a dry run with a diff; applying it re-reads the file
//! and refuses when it changed, backs it up into `rule-backups/`, writes a temporary
//! file, renames it over the original, and reads it back. A link, a file over 1 MiB,
//! a file that is not JSON, or a status line that is not a command is refused.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;
use yardmaster_core::Agent;

use super::rules::{diff_lines, DiffLine};
use super::tx;
use super::{Applied, PlanKind, Planned, WriteReport};
use crate::error::{Error, Result};

/// The largest `settings.json` Yardmaster edits.
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;
/// The report row's item.
const ITEM: &str = "statusLine";
/// The wrapper around a user's own command: `input=$(cat); printf … | '<app>' limits
/// relay >/dev/null 2>&1; printf … | (` + command + `\n)`. The newline before the
/// closing parenthesis keeps a trailing `# comment` in the user's command harmless.
const WRAP_HEAD: &str = "input=$(cat); printf '%s' \"$input\" | ";
const WRAP_MID: &str = " limits relay >/dev/null 2>&1; printf '%s' \"$input\" | (\n";
const WRAP_TAIL: &str = "\n)";
/// The status line Yardmaster adds when there is none: `'<app>' limits relay --print`.
const PRINT_TAIL: &str = " limits relay --print";
/// What marks a command that already reaches the relay, ours or added by hand.
const RELAY_MARK: &str = " limits relay";

/// What a status line change does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StatusLineChange {
    /// There was no status line: the relay becomes it.
    Add,
    /// The user's command is kept and runs after the relay.
    Wrap {
        /// The user's command, unchanged.
        command: String,
    },
    /// Undo of [`StatusLineChange::Wrap`]: the user's command comes back.
    Unwrap {
        /// The command restored.
        command: String,
    },
    /// Undo of [`StatusLineChange::Add`]: the status line is removed.
    Remove,
}

/// The dry run of a status line change. Built only by [`plan_statusline_relay`] or
/// [`plan_statusline_unrelay`]; applied only by [`apply_statusline`].
#[derive(Debug, Clone, Serialize)]
pub struct StatusLinePlan {
    /// Claude Code's user `settings.json`.
    pub path: PathBuf,
    /// What changes; `None` when the step is skipped or refused.
    pub change: Option<StatusLineChange>,
    /// The diff, in hunks with three lines of context.
    pub diff: Vec<DiffLine>,
    /// Lines added.
    pub added: usize,
    /// Lines removed.
    pub removed: usize,
    /// Write, nothing to do, or refused.
    pub step: Planned,
    /// The bytes the plan was made from; `None` when there is no file yet.
    #[serde(skip)]
    before: Option<Vec<u8>>,
    #[serde(skip)]
    after: Vec<u8>,
}

impl StatusLinePlan {
    /// The step writes when applied.
    #[must_use]
    pub fn writes(&self) -> bool {
        self.step.kind == PlanKind::Write
    }
}

/// The status line command that shows the limits: `'<exe>' limits relay --print`.
#[must_use]
pub fn relay_command(exe: &str) -> String {
    format!("{}{PRINT_TAIL}", shell_quote(exe))
}

/// `command` kept as it is, run after the same input went to the relay at `exe`.
#[must_use]
pub fn wrapped_command(exe: &str, command: &str) -> String {
    format!(
        "{WRAP_HEAD}{}{WRAP_MID}{command}{WRAP_TAIL}",
        shell_quote(exe)
    )
}

/// Whether Claude Code's status line already hands its input to a relay (set up here
/// or by hand). Reads `settings.json`; any problem reads as `false`.
#[must_use]
pub fn statusline_relayed(claude_dir: &Path) -> bool {
    let Ok(Some(bytes)) = read_settings(&claude_dir.join("settings.json")) else {
        return false;
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    matches!(current_command(&value), Ok(Some(c)) if c.contains(RELAY_MARK))
}

/// Plan making the status line hand its input to the relay at `exe` (this app's binary
/// or the CLI). Writes nothing.
///
/// # Errors
///
/// [`Error::Settings`] when `claude_dir` is not a folder, `exe` is not UTF-8, or
/// `settings.json` is a link, not a plain file, larger than 1 MiB, or unreadable.
pub fn plan_statusline_relay(claude_dir: &Path, exe: &Path) -> Result<StatusLinePlan> {
    let path = settings_path(claude_dir)?;
    let exe = exe
        .to_str()
        .ok_or_else(|| settings_err(exe, "is not a UTF-8 path"))?;
    let Some(before) = read_settings(&path)? else {
        let after = new_file(&relay_command(exe));
        return Ok(build(
            path,
            None,
            after.into_bytes(),
            Some(StatusLineChange::Add),
        ));
    };
    let parsed = match parse(&before) {
        Ok(parsed) => parsed,
        Err(why) => return Ok(refused(path, before, &why)),
    };
    let (text, value) = parsed;
    let (after, expected, change) = match current_command(&value) {
        Err(why) => return Ok(refused(path, before, &why)),
        Ok(Some(command)) if command.contains(RELAY_MARK) => {
            return Ok(skipped(
                path,
                before,
                "the status line already hands its input to Yardmaster",
            ));
        }
        Ok(Some(command)) if command.trim().is_empty() => {
            return Ok(refused(path, before, "the status line command is empty"));
        }
        Ok(Some(command)) => {
            let new = wrapped_command(exe, &command);
            let mut expected = value.clone();
            expected["statusLine"]["command"] = Value::String(new.clone());
            (
                replace_command(text, &new),
                expected,
                StatusLineChange::Wrap { command },
            )
        }
        Ok(None) => {
            let new = relay_command(exe);
            let mut expected = value.clone();
            if let Some(map) = expected.as_object_mut() {
                map.insert(
                    "statusLine".to_owned(),
                    serde_json::json!({ "type": "command", "command": new }),
                );
            }
            (
                insert_statusline(text, &new),
                expected,
                StatusLineChange::Add,
            )
        }
    };
    Ok(checked(path, before, after, &expected, change))
}

/// Plan undoing what [`plan_statusline_relay`] did. Writes nothing; a relay added by
/// hand is refused, a status line without one is skipped.
///
/// # Errors
///
/// As for [`plan_statusline_relay`].
pub fn plan_statusline_unrelay(claude_dir: &Path) -> Result<StatusLinePlan> {
    let path = settings_path(claude_dir)?;
    let Some(before) = read_settings(&path)? else {
        return Ok(build(path, None, Vec::new(), None).skip("there is no settings.json"));
    };
    let (text, value) = match parse(&before) {
        Ok(parsed) => parsed,
        Err(why) => return Ok(refused(path, before, &why)),
    };
    let (after, expected, change) = match current_command(&value) {
        Err(why) => return Ok(refused(path, before, &why)),
        Ok(None) => return Ok(skipped(path, before, "there is no status line")),
        Ok(Some(command)) => {
            if let Some(user) = unwrap(&command) {
                let mut expected = value.clone();
                expected["statusLine"]["command"] = Value::String(user.to_owned());
                (
                    replace_command(text, user),
                    expected,
                    StatusLineChange::Unwrap {
                        command: user.to_owned(),
                    },
                )
            } else if is_relay_only(&command) {
                let mut expected = value.clone();
                if let Some(map) = expected.as_object_mut() {
                    map.remove("statusLine");
                }
                (remove_statusline(text), expected, StatusLineChange::Remove)
            } else if command.contains(RELAY_MARK) {
                return Ok(refused(
                    path,
                    before,
                    "the relay in this status line was added by hand; remove it there",
                ));
            } else {
                return Ok(skipped(
                    path,
                    before,
                    "the status line does not use Yardmaster",
                ));
            }
        }
    };
    Ok(checked(path, before, after, &expected, change))
}

/// Apply a status line plan: re-check the file, back it up into `backups`, write the
/// new text atomically, and read it back. A plan that does not write is reported as
/// it was planned.
#[must_use]
pub fn apply_statusline(plan: &StatusLinePlan, backups: &Path) -> WriteReport {
    let row = if plan.writes() {
        write(plan, backups)
    } else {
        plan.step.carried()
    };
    WriteReport { results: vec![row] }
}

fn write(plan: &StatusLinePlan, backups: &Path) -> Applied {
    tx::replace(
        &plan.step,
        &plan.path,
        plan.before.as_deref(),
        &plan.after,
        backups,
        "settings.json",
        || read_settings(&plan.path),
    )
}

/* --- planning helpers ------------------------------------------------------------------ */

fn settings_path(claude_dir: &Path) -> Result<PathBuf> {
    if !claude_dir.is_dir() {
        return Err(settings_err(
            claude_dir,
            "is not a folder; is Claude Code installed?",
        ));
    }
    Ok(claude_dir.join("settings.json"))
}

fn settings_err(path: &Path, why: &str) -> Error {
    Error::Settings(format!("{}: {why}", path.display()))
}

/// The bytes of `settings.json`, `None` when there is none; a link is refused, since
/// replacing it would cut it from the file it points to.
fn read_settings(path: &Path) -> Result<Option<Vec<u8>>> {
    tx::read_plain_opt(
        path,
        MAX_SETTINGS_BYTES,
        "add the status line there by hand",
        settings_err,
    )
}

fn parse(bytes: &[u8]) -> std::result::Result<(&str, Value), String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "settings.json is not UTF-8".to_owned())?;
    let value: Value = serde_json::from_str(text)
        .map_err(|e| format!("settings.json is not valid JSON ({e}); fix it first"))?;
    Ok((text, value))
}

/// `statusLine.command`, `None` when there is no `statusLine`.
fn current_command(value: &Value) -> std::result::Result<Option<String>, String> {
    let Some(map) = value.as_object() else {
        return Err("settings.json is not a JSON object".to_owned());
    };
    let Some(line) = map.get("statusLine") else {
        return Ok(None);
    };
    let Some(line) = line.as_object() else {
        return Err("statusLine is not an object; set it up by hand".to_owned());
    };
    if line.get("type").and_then(Value::as_str) != Some("command") {
        return Err("the status line is not a command; set it up by hand".to_owned());
    }
    match line.get("command") {
        Some(Value::String(command)) => Ok(Some(command.clone())),
        _ => Err("the status line has no command; set it up by hand".to_owned()),
    }
}

/// The user's command inside our wrapper, whatever path the relay had then.
fn unwrap(command: &str) -> Option<&str> {
    let rest = command.strip_prefix(WRAP_HEAD)?;
    let (_, rest) = split_quoted(rest)?;
    rest.strip_prefix(WRAP_MID)?.strip_suffix(WRAP_TAIL)
}

/// `'<any path>' limits relay --print` and nothing else: the status line we add.
fn is_relay_only(command: &str) -> bool {
    split_quoted(command).is_some_and(|(_, rest)| rest == PRINT_TAIL)
}

/// Split a leading word quoted by [`shell_quote`] from the rest.
fn split_quoted(s: &str) -> Option<(&str, &str)> {
    if !s.starts_with('\'') {
        return None;
    }
    let mut pos = 1;
    loop {
        let end = pos + s.get(pos..)?.find('\'')?;
        if s[end..].starts_with("'\\''") {
            pos = end + 4;
        } else {
            return Some((&s[..=end], &s[end + 1..]));
        }
    }
}

/// `'/Applications/Yardmaster.app/Contents/MacOS/yardmaster-app'`, safe for a POSIX
/// shell whatever the path holds.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn new_file(command: &str) -> String {
    let command = Value::String(command.to_owned());
    format!("{{\n  \"statusLine\": {{\n    \"type\": \"command\",\n    \"command\": {command}\n  }}\n}}\n")
}

/// A plan whose text edit must parse to `expected`, or it is refused.
fn checked(
    path: PathBuf,
    before: Vec<u8>,
    after: Option<String>,
    expected: &Value,
    change: StatusLineChange,
) -> StatusLinePlan {
    match after {
        Some(after) if serde_json::from_str::<Value>(&after).ok().as_ref() == Some(expected) => {
            build(path, Some(before), after.into_bytes(), Some(change))
        }
        _ => refused(
            path,
            before,
            "the file's layout could not be edited safely; set the status line up by hand",
        ),
    }
}

fn refused(path: PathBuf, before: Vec<u8>, why: &str) -> StatusLinePlan {
    let after = before.clone();
    build(path, Some(before), after, None).refuse(why)
}

fn skipped(path: PathBuf, before: Vec<u8>, why: &str) -> StatusLinePlan {
    let after = before.clone();
    build(path, Some(before), after, None).skip(why)
}

fn build(
    path: PathBuf,
    before: Option<Vec<u8>>,
    after: Vec<u8>,
    change: Option<StatusLineChange>,
) -> StatusLinePlan {
    let old = before
        .as_deref()
        .map_or_else(String::new, |b| String::from_utf8_lossy(b).into_owned());
    let new = String::from_utf8_lossy(&after).into_owned();
    let (diff, added, removed) = if change.is_some() {
        diff_lines(&old, &new)
    } else {
        (Vec::new(), 0, 0)
    };
    let detail = match &change {
        Some(StatusLineChange::Add) => "add a status line that shows the limits",
        Some(StatusLineChange::Wrap { .. }) => {
            "hand the status line's input to Yardmaster, then run your command as before"
        }
        Some(StatusLineChange::Unwrap { .. }) => "put your status line command back",
        Some(StatusLineChange::Remove) => "remove the status line Yardmaster added",
        None => "",
    };
    let item = path.display().to_string();
    let step = Planned::new(
        &Agent::ClaudeCode,
        ITEM,
        PlanKind::Write,
        format!("{detail}; {item} is backed up first"),
    );
    StatusLinePlan {
        path,
        change,
        diff,
        added,
        removed,
        step,
        before,
        after,
    }
}

impl StatusLinePlan {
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

/* --- text edits at a value's byte span --------------------------------------------------- */

/// One `"key": value` of an object: where the key starts and the value's span.
pub(super) struct Member {
    pub(super) key: String,
    pub(super) start: usize,
    pub(super) value: (usize, usize),
}

pub(super) fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// `i` at a `"`; the index after the closing quote.
fn skip_string(b: &[u8], i: usize) -> Option<usize> {
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'"' => return Some(j + 1),
            _ => j += 1,
        }
    }
    None
}

/// The end of the value that starts at `i`.
fn skip_value(b: &[u8], i: usize) -> Option<usize> {
    match *b.get(i)? {
        b'"' => skip_string(b, i),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut j = i;
            while j < b.len() {
                match b[j] {
                    b'"' => {
                        j = skip_string(b, j)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(j + 1);
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            None
        }
        _ => {
            let mut j = i;
            while j < b.len() && !matches!(b[j], b',' | b'}' | b']') && !b[j].is_ascii_whitespace()
            {
                j += 1;
            }
            (j > i).then_some(j)
        }
    }
}

/// The members of the object whose `{` is at `open`, and the index of its `}`.
pub(super) fn object(text: &str, open: usize) -> Option<(Vec<Member>, usize)> {
    let b = text.as_bytes();
    if b.get(open) != Some(&b'{') {
        return None;
    }
    let mut members = Vec::new();
    let mut i = skip_ws(b, open + 1);
    if b.get(i) == Some(&b'}') {
        return Some((members, i));
    }
    loop {
        let start = i;
        let key_end = skip_string(b, i)?;
        let key: String = serde_json::from_str(text.get(start..key_end)?).ok()?;
        i = skip_ws(b, key_end);
        if b.get(i) != Some(&b':') {
            return None;
        }
        let value_start = skip_ws(b, i + 1);
        let value_end = skip_value(b, value_start)?;
        members.push(Member {
            key,
            start,
            value: (value_start, value_end),
        });
        i = skip_ws(b, value_end);
        match b.get(i) {
            Some(b',') => i = skip_ws(b, i + 1),
            Some(b'}') => return Some((members, i)),
            _ => return None,
        }
    }
}

/// The top-level object's `{`, its members, and its `}`.
pub(super) fn top(text: &str) -> Option<(usize, Vec<Member>, usize)> {
    let open = skip_ws(text.as_bytes(), 0);
    let (members, close) = object(text, open)?;
    Some((open, members, close))
}

/// The one member called `key`; a duplicate key is refused.
pub(super) fn only<'a>(members: &'a [Member], key: &str) -> Option<(usize, &'a Member)> {
    let mut found = members.iter().enumerate().filter(|(_, m)| m.key == key);
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

fn replace_command(text: &str, command: &str) -> Option<String> {
    let (_, members, _) = top(text)?;
    let (_, line) = only(&members, "statusLine")?;
    let (inner, _) = object(text, line.value.0)?;
    let (_, cmd) = only(&inner, "command")?;
    let (from, to) = cmd.value;
    Some(format!(
        "{}{}{}",
        &text[..from],
        Value::String(command.to_owned()),
        &text[to..]
    ))
}

fn insert_statusline(text: &str, command: &str) -> Option<String> {
    let (open, members, close) = top(text)?;
    let command = Value::String(command.to_owned());
    let (Some(first), Some(last)) = (members.first(), members.last()) else {
        return Some(format!(
            "{}{{\n  \"statusLine\": {{\n    \"type\": \"command\",\n    \"command\": {command}\n  }}\n}}{}",
            &text[..open],
            &text[close + 1..]
        ));
    };
    let block = match indent_before(text, first.start) {
        Some(ind) => format!(
            ",\n{ind}\"statusLine\": {{\n{ind}{ind}\"type\": \"command\",\n{ind}{ind}\"command\": {command}\n{ind}}}"
        ),
        None => format!(",\"statusLine\":{{\"type\":\"command\",\"command\":{command}}}"),
    };
    let at = last.value.1;
    Some(format!("{}{block}{}", &text[..at], &text[at..]))
}

fn remove_statusline(text: &str) -> Option<String> {
    let (open, members, close) = top(text)?;
    let (idx, line) = only(&members, "statusLine")?;
    if members.len() == 1 {
        return Some(format!("{}{{}}{}", &text[..open], &text[close + 1..]));
    }
    if let Some(prev) = idx.checked_sub(1).and_then(|p| members.get(p)) {
        return Some(format!(
            "{}{}",
            &text[..prev.value.1],
            &text[line.value.1..]
        ));
    }
    let next = members.get(1)?;
    Some(format!("{}{}", &text[..line.start], &text[next.start..]))
}

/// The indentation of a line that holds only whitespace before `at`, else `None` (a
/// one-line file).
pub(super) fn indent_before(text: &str, at: usize) -> Option<&str> {
    let line_start = text[..at].rfind('\n')? + 1;
    let ind = &text[line_start..at];
    (!ind.is_empty() && ind.bytes().all(|c| c == b' ' || c == b'\t')).then_some(ind)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::Outcome;
    use super::*;

    const EXE: &str = "/Applications/Yard master.app/Contents/MacOS/it's";

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "yardmaster-statusline-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".claude")).unwrap();
        dir
    }

    fn settings(home: &Path) -> PathBuf {
        home.join(".claude").join("settings.json")
    }

    fn command_in(home: &Path) -> Option<String> {
        let v: Value = serde_json::from_slice(&fs::read(settings(home)).unwrap()).unwrap();
        v["statusLine"]["command"].as_str().map(str::to_owned)
    }

    #[test]
    fn quoting_round_trips() {
        let q = shell_quote(EXE);
        assert_eq!(q, r"'/Applications/Yard master.app/Contents/MacOS/it'\''s'");
        assert_eq!(
            split_quoted(&format!("{q} rest")),
            Some((q.as_str(), " rest"))
        );
        assert!(is_relay_only(&relay_command(EXE)));
        assert!(!is_relay_only(&format!(
            "{} && echo hi",
            relay_command(EXE)
        )));
        let wrapped = wrapped_command(EXE, "~/.claude/line.sh # mine");
        assert_eq!(unwrap(&wrapped), Some("~/.claude/line.sh # mine"));
        assert_eq!(unwrap("~/.claude/line.sh"), None);
    }

    #[test]
    fn adds_a_status_line_to_a_new_file_and_removes_it() {
        let home = temp("new");
        let claude = home.join(".claude");
        let backups = home.join("backups");
        assert!(!statusline_relayed(&claude));
        let plan = plan_statusline_relay(&claude, Path::new(EXE)).unwrap();
        assert_eq!(plan.change, Some(StatusLineChange::Add));
        assert_eq!(apply_statusline(&plan, &backups).done(), 1);
        assert_eq!(command_in(&home), Some(relay_command(EXE)));
        assert!(statusline_relayed(&claude));

        // Planning again has nothing to do.
        let again = plan_statusline_relay(&claude, Path::new(EXE)).unwrap();
        assert_eq!(again.step.kind, PlanKind::Skip);

        let undo = plan_statusline_unrelay(&claude).unwrap();
        assert_eq!(undo.change, Some(StatusLineChange::Remove));
        assert_eq!(apply_statusline(&undo, &backups).done(), 1);
        assert_eq!(fs::read_to_string(settings(&home)).unwrap(), "{}\n");
        assert_eq!(fs::read_dir(&backups).unwrap().count(), 1);
    }

    #[test]
    fn inserts_after_other_settings_and_undo_restores_the_bytes() {
        let home = temp("insert");
        let claude = home.join(".claude");
        let original = "{\n  \"model\": \"opus\",\n  \"permissions\": {\n    \"allow\": [\"Bash(ls)\"]\n  }\n}\n";
        fs::write(settings(&home), original).unwrap();
        let plan = plan_statusline_relay(&claude, Path::new(EXE)).unwrap();
        assert!(plan.writes());
        assert_eq!((plan.added, plan.removed), (4, 0));
        assert_eq!(apply_statusline(&plan, &home.join("b")).done(), 1);
        let text = fs::read_to_string(settings(&home)).unwrap();
        assert!(text.starts_with("{\n  \"model\": \"opus\",\n  \"permissions\""));
        assert!(text.contains("  },\n  \"statusLine\": {\n    \"type\": \"command\",\n"));
        let undo = plan_statusline_unrelay(&claude).unwrap();
        assert_eq!(apply_statusline(&undo, &home.join("b")).done(), 1);
        assert_eq!(fs::read_to_string(settings(&home)).unwrap(), original);
    }

    #[test]
    fn wraps_an_existing_command_and_unwraps_it() {
        let home = temp("wrap");
        let claude = home.join(".claude");
        let original = "{\n  \"statusLine\": {\n    \"type\": \"command\",\n    \"command\": \"bash ~/.claude/line.sh\",\n    \"padding\": 0\n  },\n  \"model\": \"opus\"\n}";
        fs::write(settings(&home), original).unwrap();
        let plan = plan_statusline_relay(&claude, Path::new(EXE)).unwrap();
        assert_eq!(
            plan.change,
            Some(StatusLineChange::Wrap {
                command: "bash ~/.claude/line.sh".into()
            })
        );
        assert_eq!((plan.added, plan.removed), (1, 1));
        assert_eq!(apply_statusline(&plan, &home.join("b")).done(), 1);
        assert_eq!(
            command_in(&home),
            Some(wrapped_command(EXE, "bash ~/.claude/line.sh"))
        );
        // The app moved since: the undo still finds the user's command.
        fs::write(
            settings(&home),
            fs::read_to_string(settings(&home))
                .unwrap()
                .replace("Yard master.app", "Elsewhere.app"),
        )
        .unwrap();
        let undo = plan_statusline_unrelay(&claude).unwrap();
        assert_eq!(apply_statusline(&undo, &home.join("b")).done(), 1);
        assert_eq!(fs::read_to_string(settings(&home)).unwrap(), original);
    }

    #[test]
    fn compact_and_empty_files() {
        let home = temp("compact");
        let claude = home.join(".claude");
        fs::write(settings(&home), r#"{"model":"opus"}"#).unwrap();
        let plan = plan_statusline_relay(&claude, Path::new(EXE)).unwrap();
        assert_eq!(apply_statusline(&plan, &home.join("b")).done(), 1);
        assert_eq!(command_in(&home), Some(relay_command(EXE)));

        fs::write(settings(&home), "{ }").unwrap();
        let plan = plan_statusline_relay(&claude, Path::new(EXE)).unwrap();
        assert_eq!(apply_statusline(&plan, &home.join("b")).done(), 1);
        assert_eq!(command_in(&home), Some(relay_command(EXE)));
    }

    #[test]
    fn refuses_what_it_cannot_edit_safely() {
        let home = temp("refuse");
        let claude = home.join(".claude");
        let cases = [
            "{ not json",
            "[1, 2]",
            r#"{"statusLine": {"type": "static", "text": "hi"}}"#,
            r#"{"statusLine": "bash x.sh"}"#,
            r#"{"statusLine": {"type": "command", "command": "a"}, "statusLine": {"type": "command", "command": "b"}}"#,
        ];
        for case in cases {
            fs::write(settings(&home), case).unwrap();
            let plan = plan_statusline_relay(&claude, Path::new(EXE)).unwrap();
            assert_eq!(plan.step.kind, PlanKind::Refuse, "{case}");
            assert_eq!(apply_statusline(&plan, &home.join("b")).done(), 0);
            assert_eq!(fs::read_to_string(settings(&home)).unwrap(), case);
        }
        // A relay added by hand is not undone.
        fs::write(
            settings(&home),
            r#"{"statusLine": {"type": "command", "command": "x | yardmaster limits relay; y"}}"#,
        )
        .unwrap();
        assert_eq!(
            plan_statusline_unrelay(&claude).unwrap().step.kind,
            PlanKind::Refuse
        );
        // A link is refused outright.
        #[cfg(unix)]
        {
            let real = home.join("real.json");
            fs::write(&real, "{}").unwrap();
            fs::remove_file(settings(&home)).unwrap();
            std::os::unix::fs::symlink(&real, settings(&home)).unwrap();
            assert!(plan_statusline_relay(&claude, Path::new(EXE)).is_err());
        }
        assert!(plan_statusline_relay(&home.join("missing"), Path::new(EXE)).is_err());
    }

    #[test]
    fn refuses_a_stale_preview() {
        let home = temp("stale");
        let claude = home.join(".claude");
        fs::write(settings(&home), "{\n  \"model\": \"opus\"\n}\n").unwrap();
        let plan = plan_statusline_relay(&claude, Path::new(EXE)).unwrap();
        fs::write(settings(&home), "{\n  \"model\": \"sonnet\"\n}\n").unwrap();
        let report = apply_statusline(&plan, &home.join("b"));
        assert_eq!(report.results[0].outcome, Outcome::Refused);
        assert!(!fs::read_to_string(settings(&home))
            .unwrap()
            .contains("statusLine"));
    }
}
