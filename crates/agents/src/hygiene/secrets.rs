//! Credentials in the files agents keep: where they are and how many places share
//! the same one.
//!
//! Every regular file of every session ([`Session::paths`]: the transcript, subagent
//! transcripts, tool result files, edit snapshots) and the configuration files the
//! caller passes in are read line by line. Sessions kept in a database
//! ([`Session::store`], OpenCode) are read message by message, read-only, from the
//! session and message tables only (child sessions count for their parent). Each line is cut into words on ASCII
//! separators and every word is checked against a few shapes:
//!
//! | Kind | Shape | Confidence |
//! |---|---|---|
//! | known token | a prefix `redact_text` masks (`ghp_`, `sk-`, `AKIA`, …) or a payment / mail provider key (`sk_live_`, `SG.`), long enough, token characters only | high (test keys: medium) |
//! | private key | `-----BEGIN … PRIVATE KEY-----` | high |
//! | JWT | `eyJ…`.`…`.`…`, base64url, 40+ characters | high |
//! | URL credentials | `scheme://user:password@host` | high |
//! | bearer | `Bearer <16+ characters>` | medium |
//! | key = value | a sensitive key (`token`, `secret`, `password`, `api_key`, …) with a value that is not a placeholder, as `KEY=value`, `"key": "value"`, `key: value`, or `--key value` | medium |
//!
//! A hit never carries the value: only a fingerprint (a short non-cryptographic hash,
//! for grouping), the key name when there is one, and a preview of the line with the
//! value masked and the rest redacted. Scanning is parallel over files and, on the
//! maintainer's Mac, takes a few seconds for 650 MB.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;

use serde::{Deserialize, Serialize};
use yardmaster_core::redact::{is_credential_shape, redact_text, strip_control};

use super::{Confidence, Location};
use crate::jsonl::for_each_line;
use crate::model::Session;
use crate::opencode::{for_each_scan_row, ScanRow};

/// Files larger than this are skipped with a note.
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// How deep a session's directories are walked.
const MAX_DEPTH: usize = 4;
/// Hits kept per line (a dump of an environment can hold hundreds).
const MAX_HITS_PER_LINE: usize = 8;
/// How many of a line's hits its mask is built from; beyond that the first ones are used,
/// so the mask is computed once per line, not once per hit.
const PREVIEW_SPANS: usize = 64;
/// Hits kept per file.
const MAX_HITS_PER_FILE: usize = 2_000;
/// Upper bound on worker threads.
const MAX_THREADS: usize = 8;
/// Characters of context before and after the hit in a preview.
const PREVIEW_BEFORE: usize = 48;
const PREVIEW_AFTER: usize = 32;
/// Shortest and longest `key = value` value treated as a credential.
const MIN_VALUE_LEN: usize = 8;
const MAX_VALUE_LEN: usize = 512;
/// Shortest `Bearer` value.
const MIN_BEARER_LEN: usize = 16;
/// Shortest JWT.
const MIN_JWT_LEN: usize = 40;
/// Bytes sniffed for binary content.
const SNIFF_BYTES: usize = 8 * 1024;

const PRIVATE_KEY_HEADER: &str = "-----BEGIN ";
const PRIVATE_KEY_TAIL: &str = "PRIVATE KEY-----";

/// Provider prefixes beyond the ones `redact_text` knows: (prefix, label, minimum
/// length, confidence).
const EXTRA_PREFIXES: [(&str, &str, usize, Confidence); 5] = [
    ("sk_live_", "Stripe live key", 20, Confidence::High),
    ("rk_live_", "Stripe live key", 20, Confidence::High),
    ("sk_test_", "Stripe test key", 20, Confidence::Medium),
    ("rk_test_", "Stripe test key", 20, Confidence::Medium),
    ("SG.", "SendGrid key", 40, Confidence::High),
];

/// Words that mark a value as a placeholder, not a credential (lowercase).
const PLACEHOLDER_PARTS: [&str; 12] = [
    "example",
    "your",
    "xxx",
    "placeholder",
    "changeme",
    "redacted",
    "***",
    "<",
    ">",
    "${",
    "$(",
    "...",
];

/// What kind of text a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Where {
    /// Something the user typed.
    Prompt,
    /// Something the agent wrote.
    Reply,
    /// The output of a tool the agent ran.
    ToolOutput,
    /// A file the agent kept (an edit snapshot, a tool result file).
    File,
    /// A configuration file.
    Config,
    /// A transcript line of another kind (metadata, summaries).
    Other,
}

impl Where {
    /// `prompt`, `reply`, `tool output`, `file`, `config`, `other`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Reply => "reply",
            Self::ToolOutput => "tool output",
            Self::File => "file",
            Self::Config => "config",
            Self::Other => "other",
        }
    }
}

/// Kinds of credentials the scanner recognises.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretKind {
    /// A token with a well-known prefix (`ghp_`, `sk-`, `AKIA`, …).
    KnownToken,
    /// A private-key block (`-----BEGIN … PRIVATE KEY-----`).
    PrivateKey,
    /// A JSON Web Token.
    Jwt,
    /// Credentials in a URL (`scheme://user:password@host`).
    UrlCredentials,
    /// A `Bearer …` authorization value.
    Bearer,
    /// A sensitive key with a value (`API_KEY=…`, `"password": "…"`).
    KeyValue,
}

impl SecretKind {
    /// `known token`, `private key`, …
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::KnownToken => "known token",
            Self::PrivateKey => "private key",
            Self::Jwt => "JWT",
            Self::UrlCredentials => "URL credentials",
            Self::Bearer => "bearer token",
            Self::KeyValue => "key with value",
        }
    }
}

/// What to scan besides the sessions.
#[derive(Debug, Clone, Default)]
pub struct SecretOptions {
    /// Configuration files to scan as well (reported as [`Where::Config`]).
    pub files: Vec<PathBuf>,
    /// Worker threads at most; `0` uses the machine's parallelism (up to 8). A
    /// background scan passes a small number so it stays out of the way.
    pub threads: usize,
}

/// One occurrence of a credential.
#[derive(Debug, Clone, Serialize)]
pub struct SecretHit {
    /// Where.
    pub location: Location,
    /// The line around the hit, the credential masked, other secrets redacted,
    /// whitespace collapsed.
    pub preview: String,
}

/// The same credential wherever it appears.
#[derive(Debug, Clone, Serialize)]
pub struct SecretGroup {
    /// What kind.
    pub kind: SecretKind,
    /// How sure.
    pub confidence: Confidence,
    /// A short label (`GitHub token`, `AWS access key`, the key name).
    pub label: String,
    /// The key or variable name when there is one.
    pub key: Option<String>,
    /// A short hash of the value, for grouping; never the value.
    pub fingerprint: String,
    /// Every place, in scan order.
    pub hits: Vec<SecretHit>,
    /// How many distinct sessions.
    pub sessions: usize,
    /// How many distinct files.
    pub files: usize,
}

/// The result of a scan.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SecretReport {
    /// Grouped by value: high confidence first, then the most places first.
    pub groups: Vec<SecretGroup>,
    /// Files looked at.
    pub files_scanned: usize,
    /// Bytes read.
    pub bytes: u64,
    /// Files that could not be read.
    pub unreadable: usize,
    /// Skipped files and capped lines, in words.
    pub notes: Vec<String>,
}

impl SecretReport {
    /// Hits in every group.
    #[must_use]
    pub fn hit_count(&self) -> usize {
        self.groups.iter().map(|g| g.hits.len()).sum()
    }
}

/// One file to scan.
struct Target {
    path: PathBuf,
    session: Option<usize>,
    kind: TargetKind,
}

#[derive(PartialEq, Eq)]
enum TargetKind {
    /// A Claude Code or Codex transcript: `Where` is decided per line.
    Transcript,
    /// Any other file of a session.
    File,
    /// A configuration file.
    Config,
    /// A session database (OpenCode): the scanned sessions it holds, by id.
    Database(HashMap<String, usize>),
}

/// A hit before grouping.
struct RawHit {
    kind: SecretKind,
    confidence: Confidence,
    label: String,
    key: Option<String>,
    fingerprint: u64,
    /// The value's byte span in its line, for masking.
    span: (usize, usize),
    hit: SecretHit,
}

/// Scan the sessions' files and `options.files` for credentials.
#[must_use]
pub fn scan_secrets(sessions: &[Session], options: &SecretOptions) -> SecretReport {
    let mut notes = Vec::new();
    let targets = targets(sessions, options, &mut notes);
    let next = AtomicUsize::new(0);
    let found: Mutex<Vec<(usize, Vec<RawHit>)>> = Mutex::new(Vec::new());
    let totals = Mutex::new((0u64, 0usize, Vec::<String>::new()));
    let threads = thread::available_parallelism()
        .map_or(2, std::num::NonZeroUsize::get)
        .clamp(1, MAX_THREADS)
        .min(if options.threads == 0 {
            MAX_THREADS
        } else {
            options.threads
        })
        .min(targets.len().max(1));
    thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut local = Vec::new();
                let (mut bytes, mut unreadable, mut local_notes) = (0u64, 0usize, Vec::new());
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(target) = targets.get(i) else {
                        break;
                    };
                    match scan_file(target, &mut local_notes) {
                        Some((read, hits)) => {
                            bytes = bytes.saturating_add(read);
                            if !hits.is_empty() {
                                local.push((i, hits));
                            }
                        }
                        None => unreadable += 1,
                    }
                }
                if let Ok(mut f) = found.lock() {
                    f.extend(local);
                }
                if let Ok(mut t) = totals.lock() {
                    t.0 = t.0.saturating_add(bytes);
                    t.1 += unreadable;
                    t.2.extend(local_notes);
                }
            });
        }
    });
    let mut per_file = found.into_inner().unwrap_or_default();
    per_file.sort_by_key(|(i, _)| *i);
    let (bytes, unreadable, more_notes) = totals.into_inner().unwrap_or_default();
    notes.extend(more_notes);
    let groups = group(per_file.into_iter().flat_map(|(_, hits)| hits));
    SecretReport {
        groups,
        files_scanned: targets.len(),
        bytes,
        unreadable,
        notes,
    }
}

/// Every file to scan: the sessions' files (transcripts first), then the extra ones.
fn targets(sessions: &[Session], options: &SecretOptions, notes: &mut Vec<String>) -> Vec<Target> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut stores: BTreeMap<PathBuf, HashMap<String, usize>> = BTreeMap::new();
    for (index, session) in sessions.iter().enumerate() {
        if let Some(db) = &session.store {
            stores
                .entry(db.clone())
                .or_default()
                .insert(session.id.clone(), index);
        }
    }
    for (db, owners) in stores {
        let Ok(meta) = fs::metadata(&db) else {
            continue;
        };
        if meta.is_file() {
            let kind = TargetKind::Database(owners);
            push_target(&mut out, &mut seen, db, None, kind, meta.len(), notes);
        }
    }
    for (index, session) in sessions.iter().enumerate() {
        for (n, path) in session.paths.iter().enumerate() {
            let Ok(meta) = fs::symlink_metadata(path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_file() {
                let kind = if n == 0 {
                    TargetKind::Transcript
                } else {
                    file_kind(path)
                };
                push_target(
                    &mut out,
                    &mut seen,
                    path.clone(),
                    Some(index),
                    kind,
                    meta.len(),
                    notes,
                );
            } else if meta.is_dir() {
                walk(path, 0, &mut |file, len| {
                    let kind = file_kind(&file);
                    push_target(&mut out, &mut seen, file, Some(index), kind, len, notes);
                });
            }
        }
    }
    for path in &options.files {
        let Ok(meta) = fs::symlink_metadata(path) else {
            continue;
        };
        if meta.is_file() {
            push_target(
                &mut out,
                &mut seen,
                path.clone(),
                None,
                TargetKind::Config,
                meta.len(),
                notes,
            );
        }
    }
    out
}

/// Subagent transcripts are transcripts; everything else is a plain file.
fn file_kind(path: &Path) -> TargetKind {
    if path.extension().is_some_and(|e| e == "jsonl") {
        TargetKind::Transcript
    } else {
        TargetKind::File
    }
}

fn push_target(
    out: &mut Vec<Target>,
    seen: &mut BTreeSet<PathBuf>,
    path: PathBuf,
    session: Option<usize>,
    kind: TargetKind,
    len: u64,
    notes: &mut Vec<String>,
) {
    if !seen.insert(path.clone()) {
        return;
    }
    if len > MAX_FILE_BYTES {
        notes.push(format!(
            "{} skipped: {} MB is above the {} MB limit",
            path.display(),
            len / 1_000_000,
            MAX_FILE_BYTES / 1_000_000
        ));
        return;
    }
    out.push(Target {
        path,
        session,
        kind,
    });
}

/// Regular files under `dir`, links skipped, at most [`MAX_DEPTH`] deep.
fn walk(dir: &Path, depth: usize, visit: &mut impl FnMut(PathBuf, u64)) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            walk(&path, depth + 1, visit);
        } else if meta.is_file() {
            visit(path, meta.len());
        }
    }
}

/// `None` when the file cannot be read; otherwise the bytes read and the hits.
fn scan_file(target: &Target, notes: &mut Vec<String>) -> Option<(u64, Vec<RawHit>)> {
    if let TargetKind::Database(owners) = &target.kind {
        return scan_database(&target.path, owners, notes);
    }
    if target.kind != TargetKind::Transcript && is_binary(&target.path) {
        return Some((0, Vec::new()));
    }
    let mut hits = Vec::new();
    let mut bytes = 0u64;
    let mut line_no = 0u32;
    let mut capped = false;
    for_each_line(&target.path, |line| {
        line_no = line_no.saturating_add(1);
        bytes = bytes.saturating_add(line.len() as u64 + 1);
        if hits.len() >= MAX_HITS_PER_FILE {
            capped = true;
            return true;
        }
        let text = String::from_utf8_lossy(line);
        let place = match target.kind {
            TargetKind::Transcript => classify_line(&text),
            TargetKind::File | TargetKind::Database(_) => Where::File,
            TargetKind::Config => Where::Config,
        };
        let location = Location {
            file: target.path.clone(),
            line: line_no,
            session: target.session,
            r#where: place,
        };
        scan_line(&text, &location, &mut hits);
        true
    })
    .ok()?;
    if capped {
        notes.push(format!(
            "{}: only the first {MAX_HITS_PER_FILE} hits were kept",
            target.path.display()
        ));
    }
    Some((bytes, hits))
}

/// The messages of the scanned sessions in a session database; `None` when it cannot
/// be read (with a note saying why).
fn scan_database(
    db: &Path,
    owners: &HashMap<String, usize>,
    notes: &mut Vec<String>,
) -> Option<(u64, Vec<RawHit>)> {
    let mut hits = Vec::new();
    let mut bytes = 0u64;
    let mut capped = false;
    let read = for_each_scan_row(db, |row: ScanRow<'_>| {
        let Some(&session) = owners.get(row.root) else {
            return true;
        };
        if hits.len() >= MAX_HITS_PER_FILE {
            capped = true;
            return false;
        }
        bytes = bytes.saturating_add(row.text.len() as u64);
        let text = String::from_utf8_lossy(row.text);
        let location = Location {
            file: db.to_path_buf(),
            line: row.message,
            session: Some(session),
            r#where: row.place,
        };
        scan_line(&text, &location, &mut hits);
        true
    });
    if let Err(e) = read {
        notes.push(e.to_string());
        return None;
    }
    if capped {
        notes.push(format!(
            "{}: only the first {MAX_HITS_PER_FILE} hits were kept",
            db.display()
        ));
    }
    Some((bytes, hits))
}

/// A NUL byte in the first few KB means a binary file.
fn is_binary(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; SNIFF_BYTES];
    let Ok(n) = file.read(&mut buf) else {
        return false;
    };
    buf[..n].contains(&0)
}

/// What a transcript line is, from its shape (Claude Code and Codex).
fn classify_line(line: &str) -> Where {
    let head = &line[..floor_char(line, 400)];
    if head.contains("\"type\":\"tool_result\"") || head.contains("function_call_output") {
        return Where::ToolOutput;
    }
    if head.contains("\"type\":\"user\"")
        || head.contains("\"role\":\"user\"")
        || head.contains("user_message")
    {
        return Where::Prompt;
    }
    if head.contains("\"type\":\"assistant\"")
        || head.contains("\"role\":\"assistant\"")
        || head.contains("agent_message")
    {
        return Where::Reply;
    }
    Where::Other
}

#[cfg(test)]
mod timing {
    use super::*;

    #[test]
    fn a_line_of_many_key_blocks_stays_fast() {
        // 480 KB of back-to-back key blocks, one line: this took 6.7 s before the cap
        // and the single masking pass.
        let block = "-----BEGIN RSA PRIVATE KEY-----\nMIIEabcdef\n-----END RSA PRIVATE KEY-----";
        let line = block.repeat(40_000 / block.len());
        let started = std::time::Instant::now();
        let location = Location {
            file: std::path::PathBuf::from("line.txt"),
            line: 1,
            session: None,
            r#where: Where::Other,
        };
        let mut out = Vec::new();
        scan_line(&line, &location, &mut out);
        let took = started.elapsed();
        assert!(out.len() <= MAX_HITS_PER_LINE, "{} hits", out.len());
        assert!(took.as_secs_f64() < 1.0, "took {took:?}");
    }
}

/// Every hit on one line: at most [`MAX_HITS_PER_LINE`] of them, and the masked line is
/// built once for all of them.
///
/// A line of repeated private-key blocks used to emit one hit per block and sort every
/// span again for each hit, which is quadratic: a single 480 KB transcript line took
/// several seconds. Transcript lines are tool output with no length cap, so the cap and
/// the single masking pass both matter.
fn scan_line(text: &str, location: &Location, out: &mut Vec<RawHit>) {
    let start = out.len();
    scan_private_key(text, location, out);
    // `scan_words` counts its own hits; the keys found above count against the same cap.
    let left = MAX_HITS_PER_LINE.saturating_sub(out.len() - start);
    if left == 0 {
        out.truncate(start + MAX_HITS_PER_LINE);
        return;
    }
    scan_words(text, location, Some(left), out);
    let spans = spans_for_selection(out, start);
    for hit in &mut out[start..] {
        hit.hit.preview = preview(text, hit.span, &spans);
    }
}

/// The spans of the first [`PREVIEW_SPANS`] hits on this line, merged and sorted once.
fn spans_for_selection(out: &[RawHit], start: usize) -> Vec<(usize, usize)> {
    let end = (start + PREVIEW_SPANS).min(out.len());
    let mut spans: Vec<(usize, usize)> = out[start..end].iter().map(|h| h.span).collect();
    spans.sort_unstable();
    spans.dedup();
    spans
}

/// Every `-----BEGIN … PRIVATE KEY-----` block on one line (its first 64 body
/// characters are the fingerprint).
fn scan_private_key(text: &str, location: &Location, out: &mut Vec<RawHit>) {
    let mut offset = 0usize;
    while let Some(rel) = text[offset..].find(PRIVATE_KEY_HEADER) {
        let at = offset + rel;
        let header_after = at + PRIVATE_KEY_HEADER.len();
        let after = &text[header_after..];
        let Some(tail) = after.find(PRIVATE_KEY_TAIL) else {
            break;
        };
        if after[..tail].contains("-----") {
            offset = header_after;
            continue;
        }
        let body_start = header_after + tail + PRIVATE_KEY_TAIL.len();
        let (body_end, next_offset) = match text[body_start..].find("-----END") {
            Some(e) => {
                let end_pos = body_start + e;
                let close = text[end_pos + 8..]
                    .find("-----")
                    .map_or(text.len(), |i| end_pos + 8 + i + 5);
                (end_pos, close)
            }
            None => (text.len(), text.len()),
        };
        let body: String = text[body_start..body_end]
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(64)
            .collect();
        let value = if body.is_empty() {
            &text[at..body_start]
        } else {
            body.as_str()
        };
        out.push(raw(
            SecretKind::PrivateKey,
            Confidence::High,
            "private key".into(),
            None,
            value,
            (at, body_end),
            location,
        ));
        offset = next_offset;
    }
}

/// Tokens, JWTs, URL credentials, `Bearer` values, and `key = value` pairs, word by
/// word. A sensitive key (`api_key:`, `--token`, `"password" :`) makes the next
/// word its value.
fn scan_words(text: &str, location: &Location, max_hits: Option<usize>, out: &mut Vec<RawHit>) {
    let start = out.len();
    let mut pending: Option<String> = None;
    let mut prev: Option<&str> = None;
    for (word_start, word) in words(text) {
        if max_hits.is_some_and(|cap| out.len() - start >= cap) {
            break;
        }
        let step = match pending.take() {
            Some(key) => value_word(key, word, word_start, text, location),
            None => fresh_word(word, prev, word_start, text, location),
        };
        match step {
            Step::Hit(hit) => out.push(hit),
            Step::Pending(key) => pending = Some(key),
            Step::Nothing => {}
        }
        prev = Some(word);
    }
    // A `Bearer` or `key:` with nothing after it is not a hit.
}

/// What one word contributes.
enum Step {
    Hit(RawHit),
    /// A sensitive key whose value is the next word.
    Pending(String),
    Nothing,
}

/// The word after a sensitive key: its value, unless it is a separator (keep
/// waiting), `Bearer` (wait for the token), or a placeholder.
fn value_word(key: String, word: &str, word_start: usize, text: &str, location: &Location) -> Step {
    let span = (word_start, word_start + word.len());
    if is_call(text, span.1) {
        return Step::Nothing;
    }
    if word == ":" || word == "=" {
        return Step::Pending(key);
    }
    if word.eq_ignore_ascii_case("bearer") {
        return Step::Pending("Bearer".into());
    }
    if let Some((label, confidence)) = known_token(word) {
        // `GITHUB_TOKEN: ghp_…`: the shape says more than the key.
        let hit = raw(
            SecretKind::KnownToken,
            confidence,
            label.into(),
            Some(key),
            word,
            span,
            location,
        );
        return Step::Hit(hit);
    }
    if is_jwt(word) {
        let hit = raw(
            SecretKind::Jwt,
            Confidence::High,
            "JSON Web Token".into(),
            Some(key),
            word,
            span,
            location,
        );
        return Step::Hit(hit);
    }
    let bearer = key.eq_ignore_ascii_case("bearer");
    let min = if bearer {
        MIN_BEARER_LEN
    } else {
        MIN_VALUE_LEN
    };
    let Some(value) = plausible_value(word, min) else {
        return Step::Nothing;
    };
    let kind = if bearer {
        SecretKind::Bearer
    } else {
        SecretKind::KeyValue
    };
    let span = value_span(word, word_start, value);
    Step::Hit(raw(
        kind,
        Confidence::Medium,
        key.clone(),
        Some(key),
        value,
        span,
        location,
    ))
}

/// A word that does not follow a sensitive key.
fn fresh_word(
    word: &str,
    prev: Option<&str>,
    word_start: usize,
    text: &str,
    location: &Location,
) -> Step {
    let span = (word_start, word_start + word.len());
    let call = is_call(text, span.1);
    if let Some((label, confidence)) = known_token(word) {
        return Step::Hit(raw(
            SecretKind::KnownToken,
            confidence,
            label.into(),
            None,
            word,
            span,
            location,
        ));
    }
    if is_jwt(word) {
        return Step::Hit(raw(
            SecretKind::Jwt,
            Confidence::High,
            "JSON Web Token".into(),
            None,
            word,
            span,
            location,
        ));
    }
    if let Some((user, pass_start, pass_end)) = url_credentials(word) {
        return Step::Hit(raw(
            SecretKind::UrlCredentials,
            Confidence::High,
            format!("URL credentials for {user}"),
            Some(user.to_owned()),
            &word[pass_start..pass_end],
            (word_start + pass_start, word_start + pass_end),
            location,
        ));
    }
    if word.eq_ignore_ascii_case("bearer") {
        return Step::Pending("Bearer".into());
    }
    if let Some((key, value)) = joined_token(word) {
        // `GITHUB_TOKEN=ghp_…` (one word, as in a `.env` dump): the shape says more
        // than the key, whatever the key is.
        let (kind, label, confidence) = match known_token(value) {
            Some((label, confidence)) => (SecretKind::KnownToken, label, confidence),
            None => (SecretKind::Jwt, "JSON Web Token", Confidence::High),
        };
        let span = value_span(word, word_start, value);
        let key = Some(key.to_owned()).filter(|k| !k.is_empty());
        return Step::Hit(raw(
            kind,
            confidence,
            label.into(),
            key,
            value,
            span,
            location,
        ));
    }
    if let Some((key, value)) = key_value(word) {
        if call {
            return Step::Nothing;
        }
        return match plausible_value(value, MIN_VALUE_LEN) {
            Some(value) => {
                let span = value_span(word, word_start, value);
                Step::Hit(raw(
                    SecretKind::KeyValue,
                    Confidence::Medium,
                    key.to_owned(),
                    Some(key.to_owned()),
                    value,
                    span,
                    location,
                ))
            }
            None => Step::Nothing,
        };
    }
    if let Some(key) = key_expecting_value(word) {
        return Step::Pending(key.to_owned());
    }
    if word == ":" || word == "=" {
        if let Some(key) = prev.map(clean_key).filter(|k| sensitive_key(k)) {
            return Step::Pending(key.to_owned());
        }
    }
    Step::Nothing
}

/// Words on ASCII separators, with their byte offsets. `=` and `:` stay inside words.
fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let bytes = text.as_bytes();
    let mut i = 0;
    // JSON escapes (`\n`, `\t`, `\"`) are separators as a whole, so a key after an
    // escaped newline is not read as `nKEY`.
    let escape_len = |i: usize| -> usize {
        if bytes[i] == b'\\' {
            // Any run of backslashes (`\n`, `\\n` in nested JSON) plus the escaped letter.
            let run = bytes[i..].iter().take_while(|b| **b == b'\\').count();
            match bytes.get(i + run) {
                Some(b'n' | b't' | b'r' | b'"' | b'/') => run + 1,
                _ => run,
            }
        } else {
            usize::from(is_separator(bytes[i]))
        }
    };
    std::iter::from_fn(move || {
        loop {
            if i >= bytes.len() {
                return None;
            }
            let skip = escape_len(i);
            if skip == 0 {
                break;
            }
            i += skip;
        }
        let start = i;
        while i < bytes.len() && escape_len(i) == 0 {
            i += 1;
        }
        text.get(start..i).map(|w| (start, w))
    })
}

fn is_separator(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b'"' | b'\''
                | b'`'
                | b','
                | b';'
                | b'('
                | b')'
                | b'['
                | b']'
                | b'{'
                | b'}'
                | b'<'
                | b'>'
                | b'\\'
        )
}

/// A known provider prefix with a long enough token body.
fn known_token(word: &str) -> Option<(&'static str, Confidence)> {
    for (prefix, label, min_len, confidence) in EXTRA_PREFIXES {
        if word.starts_with(prefix) && word.len() >= min_len && token_chars(&word[prefix.len()..]) {
            return Some((label, confidence));
        }
    }
    if is_credential_shape(word) {
        return Some((prefix_label(word), Confidence::High));
    }
    None
}

fn token_chars(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
}

fn prefix_label(word: &str) -> &'static str {
    const LABELS: [(&str, &str); 17] = [
        ("github_pat_", "GitHub token"),
        ("ghp_", "GitHub token"),
        ("gho_", "GitHub token"),
        ("ghu_", "GitHub token"),
        ("ghs_", "GitHub token"),
        ("ghr_", "GitHub token"),
        ("glpat-", "GitLab token"),
        ("sk-ant-", "Anthropic API key"),
        ("sk-", "OpenAI-style API key"),
        ("xoxb-", "Slack token"),
        ("xoxp-", "Slack token"),
        ("xoxa-", "Slack token"),
        ("AKIA", "AWS access key"),
        ("ASIA", "AWS access key"),
        ("AIza", "Google API key"),
        ("hf_", "Hugging Face token"),
        ("npm_", "npm token"),
    ];
    LABELS
        .iter()
        .find(|(p, _)| word.starts_with(p))
        .map_or("API token", |(_, l)| l)
}

/// `eyJ…`.`…`.`…` with base64url parts, long enough.
fn is_jwt(word: &str) -> bool {
    if !word.starts_with("eyJ") || word.len() < MIN_JWT_LEN {
        return false;
    }
    let parts: Vec<&str> = word.split('.').collect();
    parts.len() == 3
        && parts[1].starts_with("eyJ")
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

/// `scheme://user:password@host` → the user and the password's span in `word`.
fn url_credentials(word: &str) -> Option<(&str, usize, usize)> {
    let scheme_end = word.find("://")?;
    let rest_start = scheme_end + 3;
    let rest = &word[rest_start..];
    let at = rest.find('@')?;
    let userinfo = &rest[..at];
    if userinfo.contains('/') || userinfo.is_empty() {
        return None;
    }
    let colon = userinfo.find(':')?;
    let password = &userinfo[colon + 1..];
    let host = rest[at + 1..].to_ascii_lowercase();
    let lower = password.to_ascii_lowercase();
    if password.is_empty()
        || password.starts_with('$')
        || password.contains("${")
        || PLACEHOLDER_PARTS.iter().any(|p| lower.contains(p))
        || matches!(lower.as_str(), "pass" | "password" | "pwd" | "secret" | "p")
        || host.starts_with("example.")
        || host.contains(".example.")
        || host.starts_with("host")
    {
        return None;
    }
    Some((&userinfo[..colon], rest_start + colon + 1, rest_start + at))
}

/// `KEY=value`, `--key=value`, `key:value` with a sensitive key.
fn key_value(word: &str) -> Option<(&str, &str)> {
    let sep = word.find(['=', ':'])?;
    if sep == 0 {
        return None;
    }
    let (key, value) = (&word[..sep], &word[sep + 1..]);
    if value.is_empty() || value.starts_with('/') && key.len() <= 8 {
        // `https://…` and friends.
        return None;
    }
    let key = clean_key(key);
    sensitive_key(key).then_some((key, value))
}

/// `KEY=value` or `key:value` in one word whose value is a known token or a JWT.
fn joined_token(word: &str) -> Option<(&str, &str)> {
    let sep = word.find(['=', ':'])?;
    let value = &word[sep + 1..];
    (known_token(value).is_some() || is_jwt(value)).then(|| (clean_key(&word[..sep]), value))
}

/// `key:`, `key=`, `--key`, `-key` with a sensitive key: the value is the next word.
fn key_expecting_value(word: &str) -> Option<&str> {
    let key = if let Some(k) = word.strip_suffix([':', '=']) {
        k
    } else if word.starts_with('-') && word.len() > 2 {
        word
    } else {
        return None;
    };
    let key = clean_key(key);
    (!key.is_empty() && sensitive_key(key)).then_some(key)
}

/// Whether a key names a credential. Unlike the redactor's substring rule, a part of
/// the key (split on `_`, `-`, `.`, and camelCase) must be the whole word: `token`,
/// `secret`, `password`, `passwd`, `pwd`, `credential(s)`, `authorization`, `apikey`,
/// or `key` next to `api` / `access` / `private` / `secret` / `client` / `consumer` /
/// `signing` / `encryption`. So `total_token_usage` and `authService` do not count,
/// `GITHUB_TOKEN`, `api_key`, and `dbPassword` do.
fn sensitive_key(key: &str) -> bool {
    const WORDS: [&str; 9] = [
        "token",
        "secret",
        "password",
        "passwd",
        "pwd",
        "credential",
        "credentials",
        "authorization",
        "apikey",
    ];
    const KEY_PARTNERS: [&str; 9] = [
        "api",
        "access",
        "private",
        "secret",
        "client",
        "consumer",
        "signing",
        "encryption",
        "auth",
    ];
    // Not a credential: a derived value (`accessTokenExpiresAt`, `tokenCount`), a
    // function (`getAccessToken`, `useToken`), or a path (`pages/forgot-password.ts`).
    const NOISE: [&str; 40] = [
        "expires",
        "expire",
        "expiry",
        "expiration",
        "date",
        "time",
        "ttl",
        "count",
        "length",
        "size",
        "type",
        "kind",
        "name",
        "id",
        "url",
        "uri",
        "path",
        "file",
        "dir",
        "enabled",
        "required",
        "error",
        "message",
        "field",
        "label",
        "input",
        "form",
        "get",
        "set",
        "has",
        "is",
        "use",
        "load",
        "fetch",
        "create",
        "generate",
        "validate",
        "verify",
        "check",
        "parse",
    ];
    if key.contains('/') || key.contains('\\') || has_file_extension(key) {
        return false;
    }
    let parts = key_parts(key);
    if parts.iter().any(|p| NOISE.contains(&p.as_str())) {
        return false;
    }
    if parts.iter().any(|p| WORDS.contains(&p.as_str())) {
        return true;
    }
    parts.iter().any(|p| p == "key") && parts.iter().any(|p| KEY_PARTNERS.contains(&p.as_str()))
}

/// `x.ts`, `x.tsx`, `x.md`: a file name, not a key.
fn has_file_extension(key: &str) -> bool {
    key.rsplit_once('.').is_some_and(|(_, ext)| {
        (1..=4).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// Lowercase parts of a key: `dbPassword` → `db`, `password`; `API_KEY` → `api`, `key`.
fn key_parts(key: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut prev_lower = false;
    for c in key.chars() {
        if c == '_' || c == '-' || c == '.' || c == '/' || c == ' ' {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            prev_lower = false;
        } else {
            if c.is_uppercase() && prev_lower && !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            current.extend(c.to_lowercase());
            prev_lower = c.is_lowercase();
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// A key without quotes, dashes, and trailing separators.
fn clean_key(key: &str) -> &str {
    key.trim_matches(['-', '"', '\'', '`', ':', '=', ' '])
}

/// The value when it is not a placeholder, reference, or trivial word.
fn plausible_value(value: &str, min_len: usize) -> Option<&str> {
    let value = value.trim_matches(['"', '\'', '`', ',', ';', '.', ')', ']', '}']);
    if value.len() < min_len || value.len() > MAX_VALUE_LEN {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    if value.starts_with('$')
        || value.starts_with('%')
        || value.starts_with('/')
        || value.starts_with('~')
        || lower.starts_with("process.env")
        || lower.starts_with("os.environ")
        || lower.starts_with("env.")
        || lower.starts_with("http")
        || PLACEHOLDER_PARTS.iter().any(|p| lower.contains(p))
        || matches!(
            lower.as_str(),
            "null" | "none" | "undefined" | "true" | "false" | "required" | "optional"
        )
    {
        return None;
    }
    let first = value.chars().next()?;
    if value.chars().all(|c| c == first) {
        return None;
    }
    looks_random(value).then_some(value)
}

/// A credential has digits and letters, or is long with mixed case; an identifier
/// (`input_tokens`, `sessionStorage.getItem`), a number, or a plain word is not.
fn looks_random(value: &str) -> bool {
    let has_digit = value.bytes().any(|b| b.is_ascii_digit());
    let has_alpha = value.bytes().any(|b| b.is_ascii_alphabetic());
    let dated = value.len() >= 10
        && value.bytes().take(4).all(|b| b.is_ascii_digit())
        && value.as_bytes()[4] == b'-';
    has_digit && has_alpha && !dated && !value.contains("?.")
}

/// The word is a function call (`getToken()`), so not a value.
fn is_call(text: &str, word_end: usize) -> bool {
    text.as_bytes().get(word_end) == Some(&b'(')
}

/// The span of `value` inside `word` (which starts at `word_start`).
fn value_span(word: &str, word_start: usize, value: &str) -> (usize, usize) {
    let offset = value.as_ptr() as usize - word.as_ptr() as usize;
    (word_start + offset, word_start + offset + value.len())
}

#[allow(clippy::too_many_arguments)] // one call per detector; the fields are the hit itself
fn raw(
    kind: SecretKind,
    confidence: Confidence,
    label: String,
    key: Option<String>,
    value: &str,
    span: (usize, usize),
    location: &Location,
) -> RawHit {
    RawHit {
        kind,
        confidence,
        label,
        key,
        fingerprint: fnv1a(value.as_bytes()),
        span,
        hit: SecretHit {
            location: location.clone(),
            preview: String::new(),
        },
    }
}

/// FNV-1a, 64-bit: a grouping key, not a cryptographic hash.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// The line around `own` with every credential span on the line masked, the rest
/// redacted, whitespace collapsed, cut to a window around `own`.
fn preview(line: &str, own: (usize, usize), spans: &[(usize, usize)]) -> String {
    let mut spans: Vec<(usize, usize)> = spans
        .iter()
        .map(|&(s, e)| (floor_char(line, s), floor_char(line, e.max(s))))
        .collect();
    if !spans.is_sorted() {
        spans.sort_unstable();
    }
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
    for (s, e) in spans {
        if let Some(last) = merged.last_mut() {
            if s < last.1 || (s == last.0 && e == last.1) {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }
    let own = (floor_char(line, own.0), floor_char(line, own.1.max(own.0)));
    let mut masked = String::with_capacity(line.len());
    let (mut own_start, mut own_end) = (0usize, 0usize);
    let mut own_found = false;
    let mut cursor = 0usize;
    for (s, e) in merged {
        if e <= cursor {
            if !own_found && s <= own.0 && own.1 <= e {
                own_start = masked.len().saturating_sub(3);
                own_end = masked.len();
                own_found = true;
            }
            continue;
        }
        let s = s.max(cursor);
        masked.push_str(&line[cursor..s]);
        let mask_start = masked.len();
        masked.push_str("***");
        let mask_end = masked.len();
        if !own_found && s <= own.0 && own.1 <= e {
            own_start = mask_start;
            own_end = mask_end;
            own_found = true;
        }
        cursor = e;
    }
    masked.push_str(&line[cursor..]);
    let before = &masked[..own_start];
    let after = &masked[own_end..];
    let lead: String = before
        .chars()
        .rev()
        .take(PREVIEW_BEFORE)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let tail: String = after.chars().take(PREVIEW_AFTER).collect();
    let mut text = String::new();
    if before.chars().count() > PREVIEW_BEFORE {
        text.push('…');
    }
    text.push_str(&lead);
    text.push_str(&masked[own_start..own_end]);
    text.push_str(&tail);
    if after.chars().count() > PREVIEW_AFTER {
        text.push('…');
    }
    let redacted = redact_text(&strip_control(&text));
    redacted.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `text` with every credential this scanner recognises replaced by `***`, the rest
/// through `redact_text` (which also masks `--token value`, `KEY=value`, URL
/// passwords, and known prefixes), control characters other than newlines and tabs
/// removed. A private-key block is masked from its `BEGIN` line through its `END`
/// line. For free text that leaves the crate: prompts, commands. Best effort: a
/// secret in an unusual shape passes through.
#[must_use]
pub fn mask_secrets(text: &str) -> String {
    let location = Location {
        file: PathBuf::new(),
        line: 0,
        session: None,
        r#where: Where::Other,
    };
    let mut out = String::with_capacity(text.len());
    let mut in_key = false;
    for (n, line) in text.split('\n').enumerate() {
        if n > 0 {
            out.push('\n');
        }
        let line = if in_key {
            if let Some(end) = line.find("-----END") {
                in_key = false;
                out.push_str("***");
                let rest = &line[end..];
                let close = rest[8..].find("-----").map_or(rest.len(), |i| i + 13);
                &rest[close..]
            } else {
                out.push_str("***");
                continue;
            }
        } else {
            line
        };
        let mut hits = Vec::new();
        scan_private_key(line, &location, &mut hits);
        let last_key_begin = hits.last().map(|h| h.span.0);
        scan_words(line, &location, None, &mut hits);
        let mut spans: Vec<(usize, usize)> = hits
            .iter()
            .map(|h| (floor_char(line, h.span.0), floor_char(line, h.span.1)))
            .collect();
        spans.sort_unstable();
        let mut masked = String::with_capacity(line.len());
        let mut cursor = 0usize;
        for (s, e) in spans {
            if e <= cursor {
                continue;
            }
            let s = s.max(cursor);
            masked.push_str(&line[cursor..s]);
            masked.push_str("***");
            cursor = e;
        }
        masked.push_str(&line[cursor..]);
        if let Some(begin) = last_key_begin {
            if line.rfind("-----END").is_none_or(|end| begin > end) {
                in_key = true;
            }
        }
        out.push_str(&redact_text(&masked));
    }
    out
}

fn floor_char(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// Group hits by kind and fingerprint, highest confidence first, most places first.
fn group(hits: impl Iterator<Item = RawHit>) -> Vec<SecretGroup> {
    let mut order: Vec<(SecretKind, u64)> = Vec::new();
    let mut groups: HashMap<(SecretKind, u64), SecretGroup> = HashMap::new();
    for raw in hits {
        let key = (raw.kind, raw.fingerprint);
        if let Some(g) = groups.get_mut(&key) {
            g.hits.push(raw.hit);
        } else {
            order.push(key);
            groups.insert(
                key,
                SecretGroup {
                    kind: raw.kind,
                    confidence: raw.confidence,
                    label: raw.label,
                    key: raw.key,
                    fingerprint: format!("{:016x}", raw.fingerprint)[..12].to_owned(),
                    hits: vec![raw.hit],
                    sessions: 0,
                    files: 0,
                },
            );
        }
    }
    let mut out: Vec<SecretGroup> = order
        .into_iter()
        .filter_map(|k| groups.remove(&k))
        .collect();
    for g in &mut out {
        g.sessions = g
            .hits
            .iter()
            .filter_map(|h| h.location.session)
            .collect::<BTreeSet<_>>()
            .len();
        g.files = g
            .hits
            .iter()
            .map(|h| &h.location.file)
            .collect::<BTreeSet<_>>()
            .len();
    }
    out.sort_by(|a, b| {
        (
            a.confidence,
            std::cmp::Reverse(a.hits.len()),
            a.kind,
            &a.label,
        )
            .cmp(&(
                b.confidence,
                std::cmp::Reverse(b.hits.len()),
                b.kind,
                &b.label,
            ))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use yardmaster_core::Agent;

    const GH: &str = "ghp_AbCdEfGhIjKlMnOpQrStUvWxYz0123456789";
    const JWT: &str = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";

    #[test]
    fn known_tokens_by_prefix() {
        assert_eq!(known_token(GH), Some(("GitHub token", Confidence::High)));
        assert_eq!(
            known_token("sk-ant-api03-abcdefghijklmnopqrstuvwxyz"),
            Some(("Anthropic API key", Confidence::High))
        );
        assert_eq!(
            known_token("AKIAFAKEFAKEFAKEFAKE"),
            Some(("AWS access key", Confidence::High))
        );
        assert_eq!(
            known_token("sk_live_abcdefghijklmnopqrstuvwxyz"),
            Some(("Stripe live key", Confidence::High))
        );
        assert_eq!(
            known_token("sk_test_abcdefghijklmnopqrstuvwxyz"),
            Some(("Stripe test key", Confidence::Medium))
        );
        assert_eq!(known_token("ghp_short"), None);
        assert_eq!(known_token("skeleton-key-of-the-castle-door"), None);
    }

    #[test]
    fn jwt_and_url_credentials() {
        assert!(is_jwt(JWT));
        assert!(!is_jwt("eyJ.eyJ.x"));
        assert!(!is_jwt("eyJhbGciOiJIUzI1NiJ9.notbase64!.sig"));
        let (user, s, e) =
            url_credentials("postgres://admin:hunter22hunter@db.local:5432/app").unwrap();
        assert_eq!(user, "admin");
        assert_eq!(
            &"postgres://admin:hunter22hunter@db.local:5432/app"[s..e],
            "hunter22hunter"
        );
        assert_eq!(url_credentials("https://example.com/a@b"), None);
        assert_eq!(url_credentials("https://user@host"), None);
        assert_eq!(url_credentials("https://user:${PASS}@host"), None);
        assert_eq!(url_credentials("http://user:pass@example.test"), None);
        assert_eq!(
            url_credentials("postgres://USER:PASSWORD@HOST:5432/db"),
            None
        );
    }

    #[test]
    fn key_values_and_placeholders() {
        assert_eq!(
            key_value("API_KEY=abcdef123456"),
            Some(("API_KEY", "abcdef123456"))
        );
        assert_eq!(
            key_value("--token=abcdef123456"),
            Some(("token", "abcdef123456"))
        );
        assert_eq!(
            key_value("password:hunter22hunter"),
            Some(("password", "hunter22hunter"))
        );
        assert_eq!(key_value("https://x.y"), None);
        assert_eq!(key_value("PATH=/usr/bin"), None);
        assert_eq!(key_expecting_value("api_key:"), Some("api_key"));
        assert_eq!(key_expecting_value("--password"), Some("password"));
        assert_eq!(key_expecting_value("name:"), None);
        assert_eq!(key_expecting_value("-v"), None);
        assert_eq!(
            plausible_value("abcdef123456", MIN_VALUE_LEN),
            Some("abcdef123456")
        );
        assert_eq!(
            plausible_value("\"abcdef123456\",", MIN_VALUE_LEN),
            Some("abcdef123456")
        );
        assert_eq!(
            plausible_value("input_tokens", MIN_VALUE_LEN),
            None,
            "an identifier"
        );
        assert_eq!(
            plausible_value("1234567890", MIN_VALUE_LEN),
            None,
            "a number"
        );
        assert_eq!(
            plausible_value("loginResponse?.accessToken", MIN_VALUE_LEN),
            None,
            "code"
        );
        assert_eq!(
            plausible_value("2026-07-27T12:04:07Z", MIN_VALUE_LEN),
            None,
            "a date"
        );
        for bad in [
            "short",
            "$API_KEY",
            "${API_KEY}",
            "<your-key-here>",
            "process.env.API_KEY",
            "xxxxxxxxxxxx",
            "your_api_key_here",
            "aaaaaaaaaaaa",
            "undefined",
            "https://example.com/token",
        ] {
            assert_eq!(plausible_value(bad, MIN_VALUE_LEN), None, "{bad}");
        }
    }

    #[test]
    fn a_token_joined_to_its_key_keeps_its_shape() {
        let loc = Location {
            file: PathBuf::from("/x"),
            line: 1,
            session: None,
            r#where: Where::ToolOutput,
        };
        let line = format!("export GITHUB_TOKEN={GH} FOO={GH} session:{JWT} API_KEY=abcdef123456");
        let mut hits = Vec::new();
        scan_line(&line, &loc, &mut hits);
        let got: Vec<(SecretKind, Confidence, Option<&str>)> = hits
            .iter()
            .map(|h| (h.kind, h.confidence, h.key.as_deref()))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    SecretKind::KnownToken,
                    Confidence::High,
                    Some("GITHUB_TOKEN")
                ),
                (SecretKind::KnownToken, Confidence::High, Some("FOO")),
                (SecretKind::Jwt, Confidence::High, Some("session")),
                (SecretKind::KeyValue, Confidence::Medium, Some("API_KEY")),
            ]
        );
        for h in &hits {
            assert!(!h.hit.preview.contains(GH) && !h.hit.preview.contains(JWT));
        }
    }

    #[test]
    fn line_scan_masks_values_in_previews() {
        let loc = Location {
            file: PathBuf::from("/x"),
            line: 1,
            session: None,
            r#where: Where::Prompt,
        };
        let line = format!(
            r#"{{"content":"export API_KEY=abcdef123456 and token {GH} then Authorization: Bearer {JWT} and -----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----"}}"#
        );
        let mut hits = Vec::new();
        scan_line(&line, &loc, &mut hits);
        let kinds: Vec<SecretKind> = hits.iter().map(|h| h.kind).collect();
        assert_eq!(
            kinds,
            vec![
                SecretKind::PrivateKey,
                SecretKind::KeyValue,
                SecretKind::KnownToken,
                SecretKind::Jwt,
            ],
            "the bearer value is a JWT, reported once as a JWT"
        );
        for h in &hits {
            assert!(!h.hit.preview.contains("abcdef123456"), "{}", h.hit.preview);
            assert!(!h.hit.preview.contains(GH), "{}", h.hit.preview);
            assert!(
                !h.hit.preview.contains("MIIEowIBAAKCAQEA"),
                "{}",
                h.hit.preview
            );
            assert!(h.hit.preview.contains("***"), "{}", h.hit.preview);
        }
        assert_eq!(hits[1].key.as_deref(), Some("API_KEY"));
        assert!(
            hits[1].hit.preview.starts_with("…")
                || hits[1].hit.preview.contains("export API_KEY=***")
        );

        let mut hits = Vec::new();
        scan_line(
            r#"{"text":"Authorization: Bearer a1b2c3d4e5f6g7h8i9j0kl"}"#,
            &loc,
            &mut hits,
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, SecretKind::Bearer);
        let mut hits = Vec::new();
        scan_line(
            r#"{"api_key": "abcdef123456", "password" : "hunter22hunter", "name": "x"}"#,
            &loc,
            &mut hits,
        );
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].key.as_deref(), Some("api_key"));
        assert_eq!(hits[1].key.as_deref(), Some("password"));
        let mut hits = Vec::new();
        scan_line(
            "nothing here: PATH=/usr/bin and name: Bob and Bearer",
            &loc,
            &mut hits,
        );
        assert!(hits.is_empty(), "{} hits", hits.len());
    }

    #[test]
    fn classifies_transcript_lines() {
        assert_eq!(
            classify_line(
                r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"x"}]}}"#
            ),
            Where::ToolOutput
        );
        assert_eq!(
            classify_line(r#"{"type":"user","message":{"content":"hi"}}"#),
            Where::Prompt
        );
        assert_eq!(
            classify_line(r#"{"type":"assistant","message":{}}"#),
            Where::Reply
        );
        assert_eq!(
            classify_line(
                r#"{"type":"response_item","payload":{"type":"function_call_output","output":"x"}}"#
            ),
            Where::ToolOutput
        );
        assert_eq!(
            classify_line(
                r#"{"type":"response_item","payload":{"type":"message","role":"assistant"}}"#
            ),
            Where::Reply
        );
        assert_eq!(
            classify_line(r#"{"type":"session_meta","payload":{}}"#),
            Where::Other
        );
    }

    #[test]
    fn scans_sessions_and_config_files_and_groups_by_value() {
        let dir = std::env::temp_dir().join(format!("yardmaster-secrets-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let project = dir.join("projects/-tmp-demo");
        let id = "11111111-1111-4111-8111-111111111111";
        let sidecar = project.join(id);
        fs::create_dir_all(sidecar.join("tool-results")).unwrap();
        fs::create_dir_all(dir.join("file-history").join(id)).unwrap();
        let transcript = project.join(format!("{id}.jsonl"));
        fs::write(
            &transcript,
            format!(
                "{{\"type\":\"user\",\"message\":{{\"content\":\"deploy with API_KEY=abcdef123456\"}}}}\n\
                 {{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"using {GH} now\"}}]}}}}\n\
                 {{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"content\":\"DATABASE_URL=postgres://app:hunter22hunter@db/x\"}}]}}}}\n\
                 not json at all\n"
            ),
        )
        .unwrap();
        fs::write(
            sidecar.join("tool-results/1.txt"),
            format!("token {GH} again\n"),
        )
        .unwrap();
        fs::write(
            dir.join("file-history").join(id).join("key.pem"),
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmU\n-----END OPENSSH PRIVATE KEY-----\n",
        )
        .unwrap();
        fs::write(
            sidecar.join("tool-results/2.bin"),
            [0u8, 1, 2, b'g', b'h', b'p', b'_'],
        )
        .unwrap();
        let config = dir.join("settings.json");
        fs::write(
            &config,
            format!("{{\"env\":{{\"GITHUB_TOKEN\":\"{GH}\"}}}}\n"),
        )
        .unwrap();

        let mut session = Session::new(Agent::ClaudeCode, id.to_owned(), transcript.clone());
        session.paths.push(sidecar.clone());
        session.paths.push(dir.join("file-history").join(id));
        let report = scan_secrets(
            &[session],
            &SecretOptions {
                files: vec![config.clone(), dir.join("missing.json")],
                threads: 2,
            },
        );
        assert_eq!(
            report.files_scanned, 5,
            "transcript, 2 tool results, snapshot, config"
        );
        assert_eq!(report.unreadable, 0);
        assert!(report.bytes > 0);

        let labels: Vec<(&str, usize)> = report
            .groups
            .iter()
            .map(|g| (g.label.as_str(), g.hits.len()))
            .collect();
        assert_eq!(
            labels,
            vec![
                ("GitHub token", 3),
                ("private key", 1),
                ("URL credentials for app", 1),
                ("API_KEY", 1),
            ]
        );
        let gh = &report.groups[0];
        assert_eq!(gh.kind, SecretKind::KnownToken);
        assert_eq!(gh.sessions, 1);
        assert_eq!(gh.files, 3);
        let wheres: Vec<Where> = gh.hits.iter().map(|h| h.location.r#where).collect();
        assert_eq!(wheres, vec![Where::Reply, Where::File, Where::Config]);
        assert_eq!(gh.hits[0].location.line, 2);
        assert_eq!(gh.hits[2].location.file, config);
        assert_eq!(gh.hits[2].location.session, None);
        assert_eq!(gh.fingerprint.len(), 12);
        let url = &report.groups[2];
        assert_eq!(url.hits[0].location.r#where, Where::ToolOutput);
        assert_eq!(url.key.as_deref(), Some("app"));
        assert_eq!(report.groups[3].confidence, Confidence::Medium);
        assert_eq!(report.groups[3].hits[0].location.r#where, Where::Prompt);

        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains(GH));
        assert!(!json.contains("hunter22hunter"));
        assert!(!json.contains("abcdef123456"));
        assert!(!json.contains("b3BlbnNzaC1rZXktdjEAAAAABG5vbmU"));
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn opencode_database_messages_are_scanned_by_session() {
        use crate::opencode::OpenCode;
        use crate::Vendor;
        use rusqlite::Connection;

        let dir = std::env::temp_dir().join(format!("ym-secrets-oc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("opencode.db");
        let _ = std::fs::remove_file(&db);
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(&format!(
            "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, parent_id TEXT, directory TEXT,
                 title TEXT, version TEXT, time_created INTEGER, time_updated INTEGER,
                 time_archived INTEGER);
             CREATE TABLE session_message (id TEXT PRIMARY KEY, session_id TEXT, type TEXT,
                 seq INTEGER, time_created INTEGER, time_updated INTEGER, data TEXT);
             CREATE TABLE credential (id TEXT PRIMARY KEY, data TEXT);
             INSERT INTO credential VALUES ('c', '{{\"token\":\"{JWT}\"}}');
             INSERT INTO session_v2 VALUES ('ses_root', NULL, '/w', 'T', '2.0', 1, 2, NULL);
             INSERT INTO session_v2 VALUES ('ses_kid', 'ses_root', '/w', 'K', '2.0', 1, 2, NULL);
             INSERT INTO session_v2 VALUES ('ses_other', NULL, '/w', 'O', '2.0', 1, 2, NULL);
             INSERT INTO session_message VALUES ('m1', 'ses_root', 'user', 0, 1, 1,
                 '{{\"text\":\"hi\"}}');
             INSERT INTO session_message VALUES ('m2', 'ses_kid', 'assistant', 0, 1, 1,
                 '{{\"content\":[{{\"type\":\"tool\",\"state\":{{\"output\":\"GITHUB_TOKEN={GH}\"}}}}]}}');
             INSERT INTO session_message VALUES ('m3', 'ses_other', 'user', 0, 1, 1,
                 '{{\"text\":\"use {GH} please\"}}');"
        ))
        .unwrap();
        drop(conn);

        let all = OpenCode::at(&dir).sessions().unwrap().sessions;
        let root: Vec<Session> = all.into_iter().filter(|s| s.id == "ses_root").collect();
        let report = scan_secrets(&root, &SecretOptions::default());
        let _ = std::fs::remove_dir_all(&dir);

        assert!(report.notes.is_empty(), "{:?}", report.notes);
        assert_eq!(report.files_scanned, 1);
        assert_eq!(report.groups.len(), 1, "the credential table is never read");
        let g = &report.groups[0];
        assert_eq!(g.kind, SecretKind::KnownToken);
        assert_eq!(g.hits.len(), 1, "ses_other was not asked for");
        let hit = &g.hits[0];
        assert_eq!(hit.location.file, db);
        assert_eq!(hit.location.line, 1);
        assert_eq!(hit.location.session, Some(0));
        assert_eq!(hit.location.r#where, Where::ToolOutput);
        assert!(!hit.preview.contains(GH));
    }

    #[test]
    fn mask_secrets_masks_more_than_eight_secrets_on_one_line() {
        let secrets: Vec<String> = (0..12)
            .map(|i| format!("API_KEY_{i}=secretval{i:02}abcd9876"))
            .collect();
        let line = secrets.join(" ");
        let masked = mask_secrets(&line);
        for i in 0..12 {
            let val = format!("secretval{i:02}abcd9876");
            assert!(
                !masked.contains(&val),
                "secret #{i} leaked in masked line: {masked}"
            );
        }
    }

    #[test]
    fn masks_multiple_private_keys_on_one_line_and_tracks_open_second_block() {
        let line = "-----BEGIN RSA PRIVATE KEY----- FIRSTKEYBODY123 -----END RSA PRIVATE KEY----- -----BEGIN EC PRIVATE KEY----- SECONDKEYBODY456\nTHIRDLINEBODY789\n-----END EC PRIVATE KEY-----";
        let masked = mask_secrets(line);
        assert!(!masked.contains("FIRSTKEYBODY123"), "{masked}");
        assert!(!masked.contains("SECONDKEYBODY456"), "{masked}");
        assert!(!masked.contains("THIRDLINEBODY789"), "{masked}");

        let loc = Location {
            file: PathBuf::from("/x"),
            line: 1,
            session: None,
            r#where: Where::File,
        };
        let mut hits = Vec::new();
        scan_line(
            "-----BEGIN RSA PRIVATE KEY----- FIRSTBODY111 -----END RSA PRIVATE KEY----- -----BEGIN EC PRIVATE KEY----- SECONDBODY222 -----END EC PRIVATE KEY-----",
            &loc,
            &mut hits,
        );
        let key_hits: Vec<_> = hits
            .iter()
            .filter(|h| h.kind == SecretKind::PrivateKey)
            .collect();
        assert_eq!(key_hits.len(), 2);
        for h in &key_hits {
            assert!(!h.hit.preview.contains("FIRSTBODY111"), "{}", h.hit.preview);
            assert!(
                !h.hit.preview.contains("SECONDBODY222"),
                "{}",
                h.hit.preview
            );
        }
    }

    #[test]
    fn preview_masks_overlapping_and_nested_spans() {
        let line = "prefix SECRET_ALPHA_TAIL_BETA suffix";
        let span_a = (7, 24); // "SECRET_ALPHA_TAIL"
        let span_b = (14, 29); // "ALPHA_TAIL_BETA"
        let nested = (14, 19); // "ALPHA"
        let p_a = preview(line, span_a, &[span_a, span_b]);
        assert!(!p_a.contains("SECRET"), "{p_a}");
        assert!(!p_a.contains("BETA"), "{p_a}");
        assert!(p_a.contains("***"), "{p_a}");

        let p_b = preview(line, span_b, &[span_a, span_b]);
        assert!(!p_b.contains("SECRET"), "{p_b}");
        assert!(!p_b.contains("BETA"), "{p_b}");
        assert!(p_b.contains("***"), "{p_b}");

        let p_nested = preview(line, nested, &[span_a, span_b, nested]);
        assert!(!p_nested.contains("SECRET"), "{p_nested}");
        assert!(!p_nested.contains("BETA"), "{p_nested}");
        assert!(p_nested.contains("***"), "{p_nested}");
    }
}
