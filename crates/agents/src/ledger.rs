//! The usage ledger: Yardmaster's own record of the tokens each session used, so token
//! totals never drop when a vendor's transcript is deleted, shortened, or rewritten.
//!
//! Kept in Yardmaster's data folder (`data_dir()/usage/ledger.json`, owner-only on Unix,
//! replaced atomically), never in a vendor folder. Per session it holds the agent, the
//! vendor's session id, the working folder, and the [`UsageSlot`]s (slot start, model,
//! token counts): ids, folders, model names, and numbers only, never a prompt, a title,
//! or transcript text.
//!
//! Only the app writes it ([`LedgerWriter`], whenever it builds usage); the CLI and the
//! MCP server read it ([`with_saved`]) and never write, not even to set a broken file
//! aside. Merging takes the larger number of each [`TokenTotals`] field per slot and
//! model, so reading a smaller transcript never lowers a count. Session lists (Sessions,
//! History, Reclaim) keep showing only what is on disk: only usage goes through
//! [`with_ledger`].

use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use yardmaster_core::Agent;

use crate::model::{Session, TokenTotals, UsageSlot};

/// Folder under the data directory.
const DIR: &str = "usage";
/// The ledger's file name.
const FILE: &str = "ledger.json";
/// Format version written into the file.
const VERSION: u32 = 1;
/// A ledger larger than this is not read (treated as broken and, by the writer, set
/// aside).
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

/// One session as the ledger keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerEntry {
    /// Which agent wrote the session.
    pub agent: Agent,
    /// The vendor's session id.
    pub id: String,
    /// Working folder, the latest one seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// When a scan last added or raised anything for this session, milliseconds since
    /// the Unix epoch.
    #[serde(default)]
    pub seen_ms: u64,
    /// Tokens per slot and model, ordered by (start, model), one entry each.
    #[serde(default)]
    pub usage: Vec<UsageSlot>,
}

impl LedgerEntry {
    /// Every token of the entry, summed over its slots.
    #[must_use]
    pub fn tokens(&self) -> TokenTotals {
        let mut total = TokenTotals::default();
        for slot in &self.usage {
            total.add(&slot.tokens);
        }
        total
    }
}

/// The ledger: every session Yardmaster has seen use tokens, by `"<agent>:<id>"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    /// Format version.
    #[serde(default = "version")]
    pub version: u32,
    /// `"<agent>:<session id>"` → the session.
    #[serde(default)]
    pub sessions: BTreeMap<String, LedgerEntry>,
}

fn version() -> u32 {
    VERSION
}

impl Default for Ledger {
    fn default() -> Self {
        Self {
            version: VERSION,
            sessions: BTreeMap::new(),
        }
    }
}

/// What reading the file found.
enum Loaded {
    Missing,
    Parsed(Ledger),
    /// Too large, not UTF-8, or not a ledger.
    Corrupt,
    /// The file is there but could not be read (permissions, I/O).
    Unreadable,
}

impl Ledger {
    /// Where the ledger lives under `data_dir`.
    #[must_use]
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(DIR).join(FILE)
    }

    /// The ledger at `path`; empty when there is none or it cannot be read. Read-only:
    /// a broken file is left where it is (the app's [`LedgerWriter`] sets it aside).
    #[must_use]
    pub fn load(path: &Path) -> Self {
        match read(path) {
            Loaded::Parsed(ledger) => ledger,
            Loaded::Missing | Loaded::Corrupt | Loaded::Unreadable => Self::default(),
        }
    }

    /// Store the ledger at `path`: a temp file (owner-only on Unix) in the same folder,
    /// then a rename.
    ///
    /// # Errors
    ///
    /// When the folder or file cannot be written.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("the ledger path has no folder"))?;
        std::fs::create_dir_all(dir)?;
        let json = serde_json::to_vec(self).map_err(io::Error::other)?;
        let tmp = crate::fsutil::unique_temp_path(dir, FILE);
        crate::claude_limits::write_private(&tmp, &json)?;
        std::fs::rename(&tmp, path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// Merge the token slots of `sessions` into the ledger: a new session is added, and
    /// for each slot and model every [`TokenTotals`] field keeps the larger of the
    /// ledger's and the session's number, so a shrunken or rewritten transcript never
    /// lowers a count. Sessions without token slots are not recorded. Returns true when
    /// anything was added or raised (or a working folder changed): only then is there
    /// something to save.
    pub fn record(&mut self, sessions: &[Session], now_ms: u64) -> bool {
        let mut changed = false;
        for s in sessions.iter().filter(|s| !s.usage.is_empty()) {
            let key = session_key(&s.agent, &s.id);
            let entry = self.sessions.entry(key).or_insert_with(|| {
                changed = true;
                LedgerEntry {
                    agent: s.agent.clone(),
                    id: s.id.clone(),
                    cwd: None,
                    seen_ms: now_ms,
                    usage: Vec::new(),
                }
            });
            let mut touched = merge_slots(&mut entry.usage, &s.usage);
            if s.cwd.is_some() && entry.cwd != s.cwd {
                entry.cwd.clone_from(&s.cwd);
                touched = true;
            }
            if touched {
                entry.seen_ms = now_ms;
                changed = true;
            }
        }
        changed
    }

    /// `sessions` with the ledger merged in, for usage only: a session on disk gets the
    /// larger number of each field per slot and model (disk or ledger), and every
    /// ledger entry whose session is no longer on disk is appended as a synthetic
    /// session ([`is_recorded_only`]: agent, id, folder, and slots; no paths, no bytes,
    /// no title), so nothing can offer to open, prune, or stop it.
    #[must_use]
    pub fn apply(&self, mut sessions: Vec<Session>) -> Vec<Session> {
        let mut on_disk: HashSet<String> = HashSet::with_capacity(sessions.len());
        for s in &mut sessions {
            let key = session_key(&s.agent, &s.id);
            // A session listed twice takes the ledger's slots once.
            if !on_disk.insert(key.clone()) {
                continue;
            }
            let Some(entry) = self.sessions.get(&key) else {
                continue;
            };
            if merge_slots(&mut s.usage, &entry.usage) {
                let mut sum = TokenTotals::default();
                for slot in &s.usage {
                    sum.add(&slot.tokens);
                }
                s.tokens = field_max(&s.tokens, &sum);
            }
        }
        for (key, entry) in &self.sessions {
            if on_disk.contains(key) || entry.usage.is_empty() {
                continue;
            }
            sessions.push(recorded_session(entry));
        }
        sessions
    }
}

/// [`Ledger::apply`] over a borrowed slice (clones the sessions).
#[must_use]
pub fn with_ledger(sessions: &[Session], ledger: &Ledger) -> Vec<Session> {
    ledger.apply(sessions.to_vec())
}

/// `sessions` merged with the ledger saved under `data_dir()`, read-only: for the CLI
/// and the MCP server, which never write it. Without a data folder, `sessions` as
/// they are.
#[must_use]
pub fn with_saved(sessions: Vec<Session>) -> Vec<Session> {
    match yardmaster_core::config::data_dir() {
        Some(dir) => Ledger::load(&Ledger::path(&dir)).apply(sessions),
        None => sessions,
    }
}

/// True for a session that exists only in the ledger: its transcript is gone, so it
/// has no paths, no database, and no size.
#[must_use]
pub fn is_recorded_only(session: &Session) -> bool {
    session.paths.is_empty() && session.store.is_none() && session.bytes == 0
}

/// The ledger's key for a session: `"<agent>:<id>"`, the agent as serialised
/// (`claude-code`, `codex`, `opencode`, …), else its label.
#[must_use]
pub fn session_key(agent: &Agent, id: &str) -> String {
    let slug = serde_json::to_value(agent)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| agent.label());
    format!("{slug}:{id}")
}

/// The app's writer: the ledger in memory, loaded once, saved after each
/// [`LedgerWriter::record`] that changed it. Only the app holds one.
#[derive(Debug)]
pub struct LedgerWriter {
    path: PathBuf,
    ledger: Ledger,
    /// False while the file is there but could not be read: saving then would replace
    /// it with less, so nothing is saved until a read succeeds.
    writable: bool,
    /// The ledger in memory holds more than the file (a save failed or was held back).
    unsaved: bool,
}

impl LedgerWriter {
    /// Load the ledger at `path`. A file that is not a ledger is renamed aside to
    /// `ledger.json.bad` (or `.bad.1`, `.bad.2`, … when taken), never deleted, and the
    /// ledger starts empty.
    #[must_use]
    pub fn open(path: PathBuf) -> Self {
        let (ledger, writable) = load_for_write(&path);
        Self {
            path,
            ledger,
            writable,
            unsaved: false,
        }
    }

    /// The ledger as it stands.
    #[must_use]
    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    /// Record `sessions` ([`Ledger::record`]) and save when that changed anything (or an
    /// earlier save did not happen). Returns whether it changed. When the file could not
    /// be read before, it is read again first; while it stays unreadable, nothing is
    /// saved.
    ///
    /// # Errors
    ///
    /// When the ledger changed but could not be saved, or the file is unreadable. The
    /// in-memory ledger keeps the change either way.
    pub fn record(&mut self, sessions: &[Session], now_ms: u64) -> io::Result<bool> {
        if !self.writable {
            let (saved, writable) = load_for_write(&self.path);
            if writable {
                // Keep what this process merged meanwhile.
                let mut merged = saved;
                merge_ledgers(&mut merged, &self.ledger);
                self.ledger = merged;
                self.writable = true;
                self.unsaved = true;
            }
        }
        let changed = self.ledger.record(sessions, now_ms);
        self.unsaved |= changed;
        if !self.writable {
            return Err(io::Error::other(format!(
                "{} could not be read; not saved",
                self.path.display()
            )));
        }
        if self.unsaved {
            self.ledger.save(&self.path)?;
            self.unsaved = false;
        }
        Ok(changed)
    }
}

fn read(path: &Path) -> Loaded {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Loaded::Missing,
        Err(_) => return Loaded::Unreadable,
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return Loaded::Unreadable;
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_FILE_BYTES {
        return Loaded::Corrupt;
    }
    match serde_json::from_slice::<Ledger>(&bytes) {
        Ok(ledger) => Loaded::Parsed(ledger),
        Err(_) => Loaded::Corrupt,
    }
}

/// The ledger at `path` for the writer, and whether saving over the file is safe.
fn load_for_write(path: &Path) -> (Ledger, bool) {
    match read(path) {
        Loaded::Parsed(ledger) => (ledger, true),
        Loaded::Missing => (Ledger::default(), true),
        Loaded::Corrupt => (Ledger::default(), set_aside(path).is_ok()),
        Loaded::Unreadable => (Ledger::default(), false),
    }
}

/// Rename a broken ledger to `<name>.bad` (or `.bad.1`, … when that is taken).
fn set_aside(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .map_or_else(|| FILE.to_owned(), |n| n.to_string_lossy().into_owned());
    for n in 0..100u32 {
        let aside = if n == 0 {
            path.with_file_name(format!("{name}.bad"))
        } else {
            path.with_file_name(format!("{name}.bad.{n}"))
        };
        if std::fs::symlink_metadata(&aside).is_ok() {
            continue;
        }
        std::fs::rename(path, &aside)?;
        return Ok(aside);
    }
    Err(io::Error::other("no free name to set the ledger aside"))
}

/// Merge `from` into `into` entry by entry, slots by field maximum.
fn merge_ledgers(into: &mut Ledger, from: &Ledger) {
    for (key, entry) in &from.sessions {
        match into.sessions.get_mut(key) {
            Some(mine) => {
                merge_slots(&mut mine.usage, &entry.usage);
                if entry.seen_ms > mine.seen_ms {
                    mine.seen_ms = entry.seen_ms;
                    if entry.cwd.is_some() {
                        mine.cwd.clone_from(&entry.cwd);
                    }
                }
            }
            None => {
                into.sessions.insert(key.clone(), entry.clone());
            }
        }
    }
}

/// Merge `from` into `into` (both ordered by (start, model), one entry each): a new
/// slot is inserted in order, a known one keeps the larger number of each field.
/// Returns true when anything was added or raised.
fn merge_slots(into: &mut Vec<UsageSlot>, from: &[UsageSlot]) -> bool {
    let mut changed = false;
    for slot in from {
        let found = into.binary_search_by(|probe| {
            (probe.start_ms, probe.model.as_deref()).cmp(&(slot.start_ms, slot.model.as_deref()))
        });
        match found {
            Ok(i) => {
                let merged = field_max(&into[i].tokens, &slot.tokens);
                if merged != into[i].tokens {
                    into[i].tokens = merged;
                    changed = true;
                }
            }
            Err(i) => {
                into.insert(i, slot.clone());
                changed = true;
            }
        }
    }
    changed
}

/// The larger of each field.
fn field_max(a: &TokenTotals, b: &TokenTotals) -> TokenTotals {
    TokenTotals {
        input: a.input.max(b.input),
        cache_read: a.cache_read.max(b.cache_read),
        cache_write: a.cache_write.max(b.cache_write),
        output: a.output.max(b.output),
        reasoning: a.reasoning.max(b.reasoning),
    }
}

/// A session known only from the ledger: agent, id, folder, slots, and their sum;
/// everything else empty (no paths, no database, no size, no title).
fn recorded_session(entry: &LedgerEntry) -> Session {
    let mut s = Session::new(entry.agent.clone(), entry.id.clone(), PathBuf::new());
    s.paths = Vec::new();
    s.cwd.clone_from(&entry.cwd);
    s.usage.clone_from(&entry.usage);
    s.tokens = entry.tokens();
    s
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;

    use super::*;
    use crate::model::USAGE_SLOT_MS;
    use crate::usage::{usage_in, UsageOptions};

    /// 2026-10-03T00:00:00Z.
    const OCT_3: u64 = 1_790_985_600_000;

    fn tokens(input: u64, output: u64) -> TokenTotals {
        TokenTotals {
            input,
            output,
            ..TokenTotals::default()
        }
    }

    fn slot(start_ms: u64, model: Option<&str>, t: TokenTotals) -> UsageSlot {
        UsageSlot {
            start_ms,
            model: model.map(str::to_owned),
            tokens: t,
        }
    }

    fn session(agent: Agent, id: &str, slots: Vec<UsageSlot>) -> Session {
        let mut s = Session::new(
            agent,
            id.to_owned(),
            PathBuf::from(format!("/t/{id}.jsonl")),
        );
        s.cwd = Some(PathBuf::from("/w/app"));
        s.bytes = 100;
        for sl in &slots {
            s.tokens.add(&sl.tokens);
        }
        s.usage = slots;
        s
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("yardmaster-ledger-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn total(sessions: &[Session]) -> u64 {
        let utc = FixedOffset::east_opt(0).unwrap();
        usage_in(sessions, &UsageOptions::default(), OCT_3 + 86_400_000, &utc)
            .total
            .total()
    }

    #[test]
    fn merging_keeps_the_larger_number_of_each_field() {
        let mut ledger = Ledger::default();
        let first = session(
            Agent::ClaudeCode,
            "a",
            vec![slot(OCT_3, Some("opus"), tokens(10, 1))],
        );
        assert!(ledger.record(&[first], 1));
        // Input shrank, output grew: each field keeps its maximum.
        let second = session(
            Agent::ClaudeCode,
            "a",
            vec![slot(OCT_3, Some("opus"), tokens(4, 7))],
        );
        assert!(ledger.record(std::slice::from_ref(&second), 2));
        let entry = &ledger.sessions["claude-code:a"];
        assert_eq!(entry.usage[0].tokens, tokens(10, 7));
        assert_eq!(entry.seen_ms, 2);
        assert!(!ledger.record(&[second], 3), "nothing new");
        assert_eq!(ledger.sessions["claude-code:a"].seen_ms, 2);
    }

    #[test]
    fn slots_stay_ordered_and_models_apart() {
        let mut ledger = Ledger::default();
        let later = session(
            Agent::Codex,
            "c",
            vec![slot(OCT_3 + USAGE_SLOT_MS, Some("gpt"), tokens(5, 0))],
        );
        ledger.record(&[later], 1);
        let earlier = session(
            Agent::Codex,
            "c",
            vec![
                slot(OCT_3, None, tokens(1, 0)),
                slot(OCT_3, Some("gpt"), tokens(2, 0)),
            ],
        );
        ledger.record(&[earlier], 2);
        let keys: Vec<_> = ledger.sessions["codex:c"]
            .usage
            .iter()
            .map(|s| (s.start_ms, s.model.clone()))
            .collect();
        assert_eq!(
            keys,
            vec![
                (OCT_3, None),
                (OCT_3, Some("gpt".to_owned())),
                (OCT_3 + USAGE_SLOT_MS, Some("gpt".to_owned())),
            ]
        );
        assert_eq!(ledger.sessions["codex:c"].tokens().input, 8);
    }

    #[test]
    fn a_deleted_session_still_counts() {
        let mut ledger = Ledger::default();
        let kept = session(
            Agent::ClaudeCode,
            "kept",
            vec![slot(OCT_3, Some("opus"), tokens(10, 0))],
        );
        let gone = session(
            Agent::OpenCode,
            "gone",
            vec![slot(OCT_3, Some("kimi-k2"), tokens(90, 0))],
        );
        ledger.record(&[kept.clone(), gone], 1);
        let merged = ledger.apply(vec![kept]);
        assert_eq!(merged.len(), 2);
        assert_eq!(total(&merged), 100);
        let report = usage_in(
            &merged,
            &UsageOptions::default(),
            OCT_3 + 86_400_000,
            &FixedOffset::east_opt(0).unwrap(),
        );
        assert!(report.untracked.is_empty(), "{:?}", report.untracked);
        assert!(report.agents.iter().any(|a| a.key == "OpenCode"));
    }

    #[test]
    fn a_shrunken_transcript_never_lowers_totals() {
        let mut ledger = Ledger::default();
        let full = session(
            Agent::GeminiCli,
            "g",
            vec![
                slot(OCT_3, Some("gemini"), tokens(50, 5)),
                slot(OCT_3 + USAGE_SLOT_MS, Some("gemini"), tokens(30, 3)),
            ],
        );
        ledger.record(&[full], 1);
        // The vendor compacted the transcript: one slot left, smaller.
        let shrunk = session(
            Agent::GeminiCli,
            "g",
            vec![slot(OCT_3, Some("gemini"), tokens(20, 1))],
        );
        assert!(!ledger.record(std::slice::from_ref(&shrunk), 2));
        let merged = ledger.apply(vec![shrunk]);
        assert_eq!(merged.len(), 1, "on disk, so not duplicated");
        assert_eq!(total(&merged), 88);
        assert_eq!(merged[0].tokens.total(), 88);
        assert_eq!(merged[0].paths.len(), 1, "the disk session keeps its paths");
    }

    #[test]
    fn synthetic_sessions_have_no_paths() {
        let mut ledger = Ledger::default();
        let gone = session(
            Agent::Codex,
            "gone",
            vec![slot(OCT_3, Some("gpt"), tokens(3, 4))],
        );
        ledger.record(&[gone], 1);
        let merged = ledger.apply(Vec::new());
        let s = &merged[0];
        assert!(is_recorded_only(s));
        assert!(s.paths.is_empty(), "{:?}", s.paths);
        assert!(s.store.is_none());
        assert_eq!(s.bytes, 0);
        assert!(s.title.is_none() && s.first_prompt.is_none());
        assert_eq!(s.cwd.as_deref(), Some(Path::new("/w/app")));
        assert_eq!(s.tokens, tokens(3, 4));
        assert!(!is_recorded_only(&session(Agent::Codex, "x", Vec::new())));
        let mut stored = Session::in_store(Agent::OpenCode, "o".into(), "/db".into());
        stored.bytes = 0;
        assert!(!is_recorded_only(&stored), "a database session is on disk");
    }

    #[test]
    fn sessions_without_tokens_are_not_recorded() {
        let mut ledger = Ledger::default();
        assert!(!ledger.record(&[session(Agent::Cursor, "u", Vec::new())], 1));
        assert!(ledger.sessions.is_empty(), "{:?}", ledger.sessions);
    }

    #[test]
    fn the_file_round_trips() {
        let dir = temp_dir("round-trip");
        let path = Ledger::path(&dir);
        assert_eq!(Ledger::load(&path), Ledger::default(), "missing is empty");
        let mut ledger = Ledger::default();
        ledger.record(
            &[
                session(
                    Agent::ClaudeCode,
                    "a",
                    vec![slot(OCT_3, Some("opus"), tokens(1, 2))],
                ),
                session(
                    Agent::Other("zed-ai".into()),
                    "z",
                    vec![slot(OCT_3, None, tokens(5, 0))],
                ),
            ],
            7,
        );
        ledger.save(&path).unwrap();
        assert_eq!(Ledger::load(&path), ledger);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("/t/"), "no transcript paths: {text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_corrupt_file_is_set_aside_by_the_writer_only() {
        let dir = temp_dir("corrupt");
        let path = Ledger::path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"{ not json").unwrap();

        // Readers leave it alone.
        assert_eq!(Ledger::load(&path), Ledger::default());
        assert!(path.is_file());

        let mut writer = LedgerWriter::open(path.clone());
        let bad = path.with_file_name("ledger.json.bad");
        assert_eq!(std::fs::read(&bad).unwrap(), b"{ not json");
        assert!(!path.exists());
        let s = session(
            Agent::Codex,
            "c",
            vec![slot(OCT_3, Some("gpt"), tokens(9, 0))],
        );
        assert!(writer.record(std::slice::from_ref(&s), 1).unwrap());
        assert_eq!(Ledger::load(&path).sessions.len(), 1);
        assert!(!writer.record(&[s], 2).unwrap(), "unchanged: not saved");

        // A second broken file does not replace the first one set aside.
        std::fs::write(&path, b"42").unwrap();
        let _ = LedgerWriter::open(path.clone());
        assert_eq!(std::fs::read(&bad).unwrap(), b"{ not json");
        assert_eq!(
            std::fs::read(path.with_file_name("ledger.json.bad.1")).unwrap(),
            b"42"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_writer_keeps_counts_across_restarts() {
        let dir = temp_dir("restart");
        let path = Ledger::path(&dir);
        let s = session(
            Agent::QwenCode,
            "q",
            vec![slot(OCT_3, Some("qwen3"), tokens(40, 2))],
        );
        LedgerWriter::open(path.clone()).record(&[s], 1).unwrap();
        // After a restart the transcript is gone; the reopened ledger still has it.
        let mut writer = LedgerWriter::open(path.clone());
        assert!(!writer.record(&[], 2).unwrap());
        let merged = writer.ledger().apply(Vec::new());
        assert_eq!(total(&merged), 42);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_file_is_never_saved_over() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("unreadable");
        let path = Ledger::path(&dir);
        let old = session(
            Agent::Codex,
            "old",
            vec![slot(OCT_3, Some("gpt"), tokens(70, 0))],
        );
        let mut ledger = Ledger::default();
        ledger.record(&[old], 1);
        ledger.save(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();

        let mut writer = LedgerWriter::open(path.clone());
        let new = session(
            Agent::ClaudeCode,
            "new",
            vec![slot(OCT_3, Some("opus"), tokens(5, 0))],
        );
        assert!(writer.record(std::slice::from_ref(&new), 2).is_err());
        assert!(!path.with_file_name("ledger.json.bad").exists());

        // Readable again: the file's sessions and this process's merge are both kept.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!writer.record(&[new], 3).unwrap());
        let saved = Ledger::load(&path);
        assert_eq!(saved.sessions.len(), 2);
        assert_eq!(total(&saved.apply(Vec::new())), 75);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keys_use_the_serialised_agent() {
        assert_eq!(session_key(&Agent::OpenCode, "x"), "opencode:x");
        assert_eq!(session_key(&Agent::ClaudeCode, "y"), "claude-code:y");
        assert_eq!(
            session_key(&Agent::Other("thing".into()), "z"),
            format!("{}:z", Agent::Other("thing".into()).label())
        );
    }
}
