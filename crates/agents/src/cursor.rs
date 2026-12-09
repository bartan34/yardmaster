//! Cursor: `~/.cursor/projects/<folder slug>/agent-transcripts/<id>/<id>.jsonl`.
//!
//! Checked 2026-11-07 against files Cursor wrote on a real machine (field names only;
//! fixtures are hand-written). Both the editor's agent and the `cursor-agent` CLI write
//! here.
//!
//! - `<folder slug>` is the working folder with the leading separator dropped and every
//!   character other than an ASCII letter, digit, or `-` turned into `-`. That loses
//!   information, so the folder is found by matching the slug against the folders the
//!   editor opened (`workspaceStorage/*/workspace.json` in its user folder), then by
//!   walking the file system one matching name at a time. A workspace without a folder
//!   has a numeric slug and no `cwd`.
//! - A line is `{"role": "user" | "assistant", "message": {"content": [...]}}` with
//!   `text` and `tool_use` (`name`, `input`) parts, or `{"type": "turn_ended",
//!   "status": …}`. There are no timestamps, model names, tokens, or tool results: times
//!   come from the file, and Cursor sessions report no usage.
//! - The editor wraps what the user typed in `<user_query>…</user_query>` beside
//!   injected blocks (`<attached_files>`, `<timestamp>`, …); only the query is kept.
//! - Subagents write `<id>/subagents/<child>.jsonl`; they are folded into the parent,
//!   whose paths are its transcript and that folder (Reclaim moves both; the emptied
//!   `<id>/` folder stays).

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;
use yardmaster_core::Agent;

use crate::claude::note_skipped;
use crate::fsutil::{files_with_ext, modified_ms, subdirs, tree_bytes};
use crate::jsonl::for_each_line;
use crate::live::{file_ends, newest_since, objects_rev, LiveFound, LiveStatus};
use crate::model::Session;
use crate::paths;
use crate::transcript::{clean_prompt, one_line, tool_detail, Entry, Speaker, FIRST_PROMPT_CHARS};
use crate::usage::ms_rfc3339;
use crate::{Error, Result, Scan, Vendor};

/// Folder of a project's agent transcripts.
const TRANSCRIPTS: &str = "agent-transcripts";

/// Deepest folder level the slug probe descends to.
const PROBE_DEPTH: usize = 16;

/// Most directory-probe steps for one slug before giving up (guards against
/// exponential backtracking on ambiguous hyphenated paths).
const MAX_PROBE_STEPS: usize = 2000;

/// Reader for Cursor's agent transcripts.
#[derive(Debug, Clone)]
pub struct Cursor {
    root: PathBuf,
    user_dir: Option<PathBuf>,
}

impl Cursor {
    /// Read the Cursor directory at `root` (normally `~/.cursor`), resolving folders
    /// through the editor's default user folder.
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            user_dir: paths::cursor_user_dir(),
        }
    }

    /// Resolve folders through this editor user folder instead (`None`: by probing
    /// the file system only). For tests.
    #[must_use]
    pub fn with_user_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.user_dir = dir;
        self
    }
}

impl Vendor for Cursor {
    fn agent(&self) -> Agent {
        Agent::Cursor
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn sessions(&self) -> Result<Scan> {
        let projects_dir = self.root.join("projects");
        let mut scan = Scan::default();
        if !projects_dir.is_dir() {
            return Ok(scan);
        }
        let projects = subdirs(&projects_dir).map_err(|source| Error::Io {
            path: projects_dir.clone(),
            source,
        })?;
        let mut folders = self
            .user_dir
            .as_deref()
            .map(opened_folders)
            .unwrap_or_default();
        for project in projects {
            let transcripts = project.join(TRANSCRIPTS);
            if !transcripts.is_dir() {
                continue;
            }
            let cwd = project
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|slug| folder_for(slug, &mut folders));
            for dir in subdirs(&transcripts).unwrap_or_default() {
                let Some(id) = dir.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                    continue;
                };
                let path = dir.join(format!("{id}.jsonl"));
                if !path.is_file() {
                    continue;
                }
                match read_session(&id, &path, cwd.as_deref()) {
                    Ok(session) => scan.sessions.push(session),
                    Err(err) => scan
                        .notes
                        .push(format!("Cursor: cannot read {}: {err}", path.display())),
                }
            }
        }
        note_skipped(&mut scan, "Cursor");
        scan.sort_newest_first();
        Ok(scan)
    }
}

/// One session folder: the transcript, then its subagents folded in.
fn read_session(id: &str, path: &Path, cwd: Option<&Path>) -> std::io::Result<Session> {
    let mut s = read_transcript(id, path)?;
    s.cwd = cwd.map(Path::to_path_buf);
    let subagents = path.with_file_name("subagents");
    if subagents.is_dir() {
        for file in files_with_ext(&subagents, "jsonl").unwrap_or_default() {
            let child_id = file
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_owned();
            if let Ok(mut child) = read_transcript(&child_id, &file) {
                // The folder is listed once, below; its files are not separate paths.
                child.paths.clear();
                child.bytes = 0;
                s.absorb(child);
            }
        }
        s.paths.push(subagents);
    }
    s.bytes = s.paths.iter().map(|p| tree_bytes(p)).sum();
    Ok(s)
}

/// A transcript file on its own: prompts, turns, and times from the file.
fn read_transcript(id: &str, path: &Path) -> std::io::Result<Session> {
    let mut s = Session::new(Agent::Cursor, id.to_owned(), path.to_path_buf());
    let mut entries = Vec::new();
    s.skipped_lines = for_each_line(path, |l| line_into(l, &mut entries))?;
    for e in &entries {
        if let Entry::Message {
            speaker: Speaker::User,
            text,
            ..
        } = e
        {
            s.turns = s.turns.saturating_add(1);
            if s.first_prompt.is_none() {
                s.first_prompt = Some(one_line(text, FIRST_PROMPT_CHARS));
            }
        }
    }
    let meta = fs::metadata(path)?;
    let created = meta
        .created()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| u64::try_from(d.as_millis()).ok());
    s.modified_ms = modified_ms(path);
    if let Some(ms) = created.or(s.modified_ms) {
        s.saw_timestamp(&ms_rfc3339(ms));
    }
    if let Some(ms) = s.modified_ms {
        s.saw_timestamp(&ms_rfc3339(ms));
    }
    s.bytes = meta.len();
    Ok(s)
}

/* --- Folders ----------------------------------------------------------------------- */

/// Cursor's project slug for a folder.
pub(crate) fn slug(folder: &Path) -> String {
    let text = folder.to_string_lossy();
    // A verbatim prefix (`\\?\C:\...`) is how `canonicalize` spells a Windows path;
    // Cursor never sees it.
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    // Windows: `C:\Users\me` is `c-Users-me` (lower-case drive letter, no colon).
    let drive = match text.as_bytes() {
        [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic() => Some(d.to_ascii_lowercase()),
        _ => None,
    };
    let text = match drive {
        Some(d) => format!("{}-{}", char::from(d), &text[3..]),
        None => text.to_string(),
    };
    text.trim_start_matches(['/', '\\'])
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// Slug → folder for every folder the editor opened (`workspace.json`'s `folder`, a
/// `file://` URI). Unreadable entries are skipped.
fn opened_folders(user_dir: &Path) -> HashMap<String, Option<PathBuf>> {
    #[derive(Deserialize)]
    struct Workspace {
        folder: Option<String>,
    }
    let mut out = HashMap::new();
    for dir in subdirs(&user_dir.join("workspaceStorage")).unwrap_or_default() {
        let Ok(bytes) = fs::read(dir.join("workspace.json")) else {
            continue;
        };
        let Some(folder) = serde_json::from_slice::<Workspace>(&bytes)
            .ok()
            .and_then(|w| w.folder)
            .and_then(|uri| file_uri_path(&uri))
        else {
            continue;
        };
        out.insert(slug(&folder), Some(folder));
    }
    out
}

/// The path of a `file://` URI, percent-decoded. Other schemes (remote folders) have
/// no local path.
pub(crate) fn file_uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3)?;
            let value = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
            out.push(value);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let text = String::from_utf8(out).ok()?;
    // `file:///c:/Users/x` on Windows.
    let text = match text.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() && cfg!(windows) => {
            text[1..].to_owned()
        }
        _ => text,
    };
    (!text.is_empty()).then(|| PathBuf::from(text))
}

/// The folder a slug stands for: a folder the editor opened, else one found by
/// walking the file system. Numeric slugs are workspaces without a folder. Answers
/// are remembered in `known`.
fn folder_for(slug: &str, known: &mut HashMap<String, Option<PathBuf>>) -> Option<PathBuf> {
    if let Some(found) = known.get(slug) {
        return found.clone();
    }
    let found = if slug.bytes().all(|b| b.is_ascii_digit()) {
        None
    } else {
        probe(slug)
    };
    known.insert(slug.to_owned(), found.clone());
    found
}

/// Walk down from the file-system root, entering only folders whose slug is a prefix
/// of what is left of `slug`. Unix only: a Windows slug starts with a drive letter.
fn probe(slug: &str) -> Option<PathBuf> {
    let mut steps = 0usize;
    if cfg!(windows) {
        // The slug starts with the lower-case drive letter: `c-Users-me-proj`.
        let (letter, rest) = slug.split_once('-')?;
        let mut chars = letter.chars();
        let drive = chars.next().filter(char::is_ascii_alphabetic)?;
        if chars.next().is_some() {
            return None;
        }
        let root = PathBuf::from(format!("{}:\\", drive.to_ascii_uppercase()));
        return probe_in(&root, rest, 0, &mut steps);
    }
    probe_in(Path::new("/"), slug, 0, &mut steps)
}

fn probe_in(dir: &Path, rest: &str, depth: usize, steps: &mut usize) -> Option<PathBuf> {
    if depth >= PROBE_DEPTH || *steps >= MAX_PROBE_STEPS {
        return None;
    }
    *steps += 1;
    let mut children = subdirs(dir).ok()?;
    // Longer names first: `my-app` must win over `my` for `my-app-web`.
    children.sort_by_key(|c| std::cmp::Reverse(c.as_os_str().len()));
    for child in children {
        if *steps >= MAX_PROBE_STEPS {
            return None;
        }
        let Some(Component::Normal(name)) = child.components().next_back() else {
            continue;
        };
        let part = slug(Path::new(name));
        if part.is_empty() {
            continue;
        }
        if rest == part {
            return Some(child);
        }
        if let Some(below) = rest.strip_prefix(&part).and_then(|r| r.strip_prefix('-')) {
            if let Some(found) = probe_in(&child, below, depth + 1, steps) {
                return Some(found);
            }
        }
    }
    None
}

/* --- Records ----------------------------------------------------------------------- */

#[derive(Deserialize)]
struct Line {
    role: Option<String>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<Value>,
}

/// Append the entries of one transcript line; `false` when it is not JSON.
fn line_into(bytes: &[u8], out: &mut Vec<Entry>) -> bool {
    let Ok(line) = serde_json::from_slice::<Line>(bytes) else {
        return false;
    };
    let content = line.message.and_then(|m| m.content);
    match (line.role.as_deref(), content) {
        (Some("user"), Some(content)) => {
            let text = parts(&content)
                .filter_map(|p| match p.get("type").and_then(Value::as_str) {
                    Some("text") | None => p.get("text").and_then(Value::as_str).map(str::to_owned),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            if let Some(text) = user_text(&text) {
                out.push(Entry::Message {
                    speaker: Speaker::User,
                    text,
                    at: None,
                });
            }
        }
        (Some("assistant"), Some(content)) => {
            for part in parts(&content) {
                match part.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let text = part.get("text").and_then(Value::as_str).unwrap_or("");
                        if !text.trim().is_empty() {
                            out.push(Entry::Message {
                                speaker: Speaker::Assistant,
                                text: text.trim().to_owned(),
                                at: None,
                            });
                        }
                    }
                    Some("tool_use") => {
                        if let Some(name) = part
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|n| !n.is_empty())
                        {
                            out.push(Entry::Tool {
                                name: name.to_owned(),
                                detail: part.get("input").and_then(tool_detail),
                                at: None,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    true
}

/// Append the entries of one transcript line (for [`crate::transcript`]).
pub(crate) fn parse_line(bytes: &[u8], out: &mut Vec<Entry>) {
    line_into(bytes, out);
}

/// Content parts: an array of objects, or a bare string as one text part.
fn parts(content: &Value) -> Box<dyn Iterator<Item = Value> + '_> {
    match content {
        Value::Array(items) => Box::new(items.iter().cloned()),
        Value::String(s) => Box::new(std::iter::once(serde_json::json!({"text": s}))),
        _ => Box::new(std::iter::empty()),
    }
}

/// What the user typed: the `<user_query>` blocks when the editor wrapped the
/// message, else the text with injected blocks removed.
fn user_text(raw: &str) -> Option<String> {
    let mut queries = Vec::new();
    let mut rest = raw;
    while let Some(start) = rest.find("<user_query>") {
        let after = &rest[start + "<user_query>".len()..];
        let Some(end) = after.find("</user_query>") else {
            break;
        };
        let q = after[..end].trim();
        if !q.is_empty() {
            queries.push(q);
        }
        rest = &after[end + "</user_query>".len()..];
    }
    if queries.is_empty() {
        clean_prompt(raw)
    } else {
        Some(queries.join("\n"))
    }
}

/* --- Live -------------------------------------------------------------------------- */

/// The newest transcript of the project in `cwd` written since `started_ms`. Reads
/// the first and last 64 KiB only.
pub(crate) fn newest_in(root: &Path, cwd: &Path, started_ms: Option<u64>) -> Option<LiveFound> {
    let transcripts = root.join("projects").join(slug(cwd)).join(TRANSCRIPTS);
    let files = subdirs(&transcripts)
        .ok()?
        .into_iter()
        .filter_map(|dir| {
            let id = dir.file_name()?.to_str()?.to_owned();
            Some(dir.join(format!("{id}.jsonl")))
        })
        .filter(|p| p.is_file());
    let path = newest_since(files, started_ms)?;
    let id = path.file_stem()?.to_str()?.to_owned();
    let (_, tail) = file_ends(&path)?;
    Some(LiveFound {
        id,
        title: None,
        status: status_from_tail(&tail),
        since_ms: modified_ms(&path),
        transcript: path,
    })
}

/// Idle after `turn_ended`, working while a turn has records after its prompt.
fn status_from_tail(tail: &[u8]) -> LiveStatus {
    for v in objects_rev(tail) {
        if v.get("type").and_then(Value::as_str) == Some("turn_ended") {
            return LiveStatus::Idle;
        }
        if matches!(
            v.get("role").and_then(Value::as_str),
            Some("user" | "assistant")
        ) {
            return LiveStatus::Working;
        }
    }
    LiveStatus::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(lines: &[&str]) -> Vec<Entry> {
        let mut out = Vec::new();
        for l in lines {
            line_into(l.as_bytes(), &mut out);
        }
        out
    }

    #[test]
    fn slugs_match_cursor() {
        assert_eq!(slug(Path::new("/Users/me/my_app.v2")), "Users-me-my-app-v2");
        assert_eq!(slug(Path::new("/w/proje çalışma")), "w-proje--al--ma");
        assert_eq!(
            file_uri_path("file:///Users/me/My%20App").as_deref(),
            Some(Path::new("/Users/me/My App"))
        );
        assert_eq!(file_uri_path("vscode-remote://ssh/x"), None);
    }

    #[test]
    fn windows_slugs() {
        assert_eq!(slug(Path::new(r"C:\Users\me\my_app")), "c-Users-me-my-app");
        assert_eq!(slug(Path::new(r"\\?\D:\w\p")), "d-w-p");
    }

    #[test]
    fn prompts_tools_and_injected_context() {
        let e = entries(&[
            r#"{"role":"user","message":{"content":[{"type":"text","text":"<timestamp>Today</timestamp>\n<attached_files>a.rs</attached_files>\n<user_query>\nfix the build\n</user_query>"}]}}"#,
            r#"{"role":"assistant","message":{"content":[{"type":"text","text":"Looking."},{"type":"tool_use","name":"Shell","input":{"command":"cargo build","working_directory":"/w"}},{"type":"tool_use","name":"Glob","input":{"glob_pattern":"**/*.rs","target_directory":"/w"}}]}}"#,
            r#"{"type":"turn_ended","status":"success"}"#,
            r#"{"role":"user","message":{"content":"<attached_files>x</attached_files>"}}"#,
        ]);
        let shown: Vec<String> = e
            .iter()
            .map(|e| match e {
                Entry::Message { text, .. } => text.clone(),
                Entry::Tool { name, detail, .. } => {
                    format!("{name}: {}", detail.as_deref().unwrap_or(""))
                }
            })
            .collect();
        assert_eq!(
            shown,
            vec![
                "fix the build",
                "Looking.",
                "Shell: cargo build",
                "Glob: **/*.rs"
            ]
        );
    }

    #[test]
    fn live_state() {
        let user = r#"{"role":"user","message":{"content":[{"type":"text","text":"go"}]}}"#;
        let done = r#"{"type":"turn_ended","status":"success"}"#;
        assert_eq!(status_from_tail(user.as_bytes()), LiveStatus::Working);
        assert_eq!(
            status_from_tail(format!("partial\n{user}\n{done}\n").as_bytes()),
            LiveStatus::Idle
        );
        assert_eq!(status_from_tail(b"nothing"), LiveStatus::Unknown);
    }

    #[test]
    fn probe_walks_matching_names() {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap();
        // `canonicalize` returns a verbatim `\\?\C:\...` path on Windows.
        let base = PathBuf::from(base.to_string_lossy().trim_start_matches(r"\\?\"));
        let dir = base.join(format!("ym-cursor-probe-{}", std::process::id()));
        let target = dir.join("my_app").join("web.v2");
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(dir.join("my")).unwrap();
        let rest = format!("{}-my-app-web-v2", slug(&dir));
        assert_eq!(probe(&rest), Some(target));
        let mut capped = MAX_PROBE_STEPS;
        assert_eq!(probe_in(&dir, "my-app-web-v2", 0, &mut capped), None);
        fs::remove_dir_all(dir).unwrap();
    }
}
