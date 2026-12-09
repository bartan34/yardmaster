//! The only mover. Every removal Yardmaster makes is a move into the system Trash,
//! recorded in a journal so the app can put it back.
//!
//! - **macOS**: a rename into `~/.Trash`, named the way Finder names duplicates
//!   (`Cache`, `Cache 2`, …).
//! - **Linux** (and other Unix-likes): the freedesktop.org Trash in
//!   `$XDG_DATA_HOME/Trash` (`~/.local/share/Trash`): the name is reserved by creating
//!   `info/<name>.trashinfo` (original path and deletion time, so file managers can
//!   restore it too), then the item is renamed into `files/<name>`.
//! - **Windows**: the Recycle Bin, through the `trash` crate.
//!
//! Only items on the home folder's volume are moved: a rename across volumes fails and
//! is reported, never replaced by a copy. Nothing here decides *whether* something may
//! go; the two planners do that (`clean::plan_clean` here, `prune` in
//! `yardmaster-agents`), and their plans are the only callers of [`BatchWriter`]. The
//! mover still refuses a few paths whatever a caller asks: relative paths, paths with
//! `..`, the root, the home folder or any folder above it, the Trash itself, and the
//! journal's folder.
//!
//! The journal (`trash.jsonl` in `data_dir()/reclaim`) is append-only, one JSON object
//! per line, owner-only on Unix. An item's lines are written after all of its paths
//! moved and in one write; when that write fails the paths are moved back, so the
//! journal never lists an item that is not in the Trash because of Yardmaster. A
//! restore appends a `restored` line and leaves the old lines as they are.
//!
//! Each line also records what identifies the path in the Trash ([`Ident`]: device,
//! inode, and creation time where the file system has them). Once the Trash is emptied,
//! another item may get the same name there; it reads as gone and is never put back in
//! the first one's place.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde::{Deserialize, Serialize};

use crate::env::{Env, Os};
use crate::scan::now_ms;

/// File name of the journal inside the state folder.
pub const JOURNAL: &str = "trash.jsonl";

/// Batches made by this process, so two in the same millisecond get different ids.
static BATCHES: AtomicU32 = AtomicU32::new(0);

/// The system Trash for one user, and Yardmaster's journal of what it put there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trash {
    os: Os,
    home: PathBuf,
    /// `~/.Trash` on macOS, `$XDG_DATA_HOME/Trash` on Linux, unused on Windows.
    bin: PathBuf,
    /// The folder holding the journal (`data_dir()/reclaim`).
    state: PathBuf,
}

/// One path moved into the Trash, as the journal records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moved {
    /// The batch (one clean or prune run).
    pub batch: String,
    /// The item within the batch; an item's paths move and come back together.
    pub item: u32,
    /// When its batch began, Unix ms.
    pub at_ms: u64,
    /// When this path itself moved, Unix ms; `None` in journals from before this was
    /// recorded. A batch can run for minutes, so the Recycle Bin's deletion time is
    /// matched against this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_ms: Option<u64>,
    /// What moved it: a catalog target id (`npm-cache`) or `agent:<kind>` for agent data.
    pub what: String,
    /// The item's name in the list.
    pub label: String,
    /// Where it was.
    pub original: PathBuf,
    /// Where it is in the Trash; `None` on Windows, where the Recycle Bin decides.
    pub trashed: Option<PathBuf>,
    /// Linux: the `.trashinfo` file written for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<PathBuf>,
    /// What identifies it in the Trash; `None` in journals from before this was
    /// recorded, on Windows, or when the Trash could not be looked into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ident: Option<Ident>,
    /// Bytes it held on disk when it moved.
    pub bytes: u64,
}

/// What tells the path Yardmaster moved apart from another item that later got the
/// same name in the Trash. Each part is `None` where the platform or file system does
/// not report it; only parts known on both sides are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ident {
    /// Device (Unix).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dev: Option<u64>,
    /// Inode (Unix).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ino: Option<u64>,
    /// Creation time, ns since the Unix epoch, where the file system keeps one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub born_ns: Option<u64>,
}

impl Ident {
    /// The identity of what `meta` describes; `None` when nothing identifying is known.
    #[must_use]
    pub fn of(meta: &fs::Metadata) -> Option<Self> {
        #[cfg(unix)]
        let (dev, ino) = {
            use std::os::unix::fs::MetadataExt;
            (Some(meta.dev()), Some(meta.ino()))
        };
        #[cfg(not(unix))]
        let (dev, ino) = (None, None);
        let born_ns = meta
            .created()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| u64::try_from(d.as_nanos()).ok());
        let ident = Self { dev, ino, born_ns };
        (ident.dev.is_some() || ident.born_ns.is_some()).then_some(ident)
    }

    /// Whether `now` can be the same path: every part known on both sides matches, and
    /// at least one part was compared.
    #[must_use]
    pub fn matches(&self, now: &Self) -> bool {
        let mut compared = false;
        for (a, b) in [
            (self.dev, now.dev),
            (self.ino, now.ino),
            (self.born_ns, now.born_ns),
        ] {
            if let (Some(a), Some(b)) = (a, b) {
                if a != b {
                    return false;
                }
                compared = true;
            }
        }
        compared
    }
}

/// What is at `trashed` now, compared with what was recorded there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    /// The recorded path (or nothing was recorded to compare with).
    Same,
    /// Nothing there.
    Gone,
    /// Something else with the same name.
    Other,
    /// The Trash could not be looked into.
    Unknown,
}

fn found_at(trashed: &Path, ident: Option<&Ident>) -> Found {
    match fs::symlink_metadata(trashed) {
        Ok(meta) => match (ident, Ident::of(&meta)) {
            (Some(was), Some(now)) if !was.matches(&now) => Found::Other,
            _ => Found::Same,
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => Found::Gone,
        Err(_) => Found::Unknown,
    }
}

/// One journal line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Line {
    // Boxed: a moved record is far larger than a restore line (clippy, Windows paths).
    Moved(Box<Moved>),
    Restored {
        batch: String,
        item: u32,
        at_ms: u64,
    },
}

/// Where an item from the journal is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ItemState {
    /// Still in the Trash, where Yardmaster put it.
    InTrash,
    /// Put back by Yardmaster.
    Restored {
        /// When, Unix ms.
        at_ms: u64,
    },
    /// No longer in the Trash: emptied, or moved out by hand.
    Gone,
    /// The Trash could not be looked into (macOS privacy settings).
    Unknown,
}

/// One path of a trashed item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrashedPath {
    /// Where it was.
    pub original: PathBuf,
    /// Where it is in the Trash, when known.
    pub trashed: Option<PathBuf>,
}

/// One item Yardmaster moved to the Trash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrashedItem {
    /// Its batch.
    pub batch: String,
    /// Its number within the batch.
    pub item: u32,
    /// What moved it (target id, or `agent:<kind>`).
    pub what: String,
    /// Its name in the list.
    pub label: String,
    /// Bytes it held.
    pub bytes: u64,
    /// Its paths, main one first.
    pub paths: Vec<TrashedPath>,
    /// Where it is now.
    pub state: ItemState,
}

/// One clean or prune run, as the journal records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrashBatch {
    /// Batch id: `<unix ms>-<pid>-<n>`.
    pub id: String,
    /// When it ran, Unix ms.
    pub at_ms: u64,
    /// Bytes of its items that are still in the Trash.
    pub bytes_in_trash: u64,
    /// Its items, in the order they moved.
    pub items: Vec<TrashedItem>,
}

/// What a restore did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RestoreReport {
    /// Items now back where they were: label and bytes.
    pub restored: Vec<(String, u64)>,
    /// Items left in the Trash: label and why.
    pub failed: Vec<(String, String)>,
    /// Items already restored, or no longer in the Trash: label and why.
    pub skipped: Vec<(String, String)>,
}

impl Trash {
    /// The Trash of `env`'s user, with the journal in `state` (`data_dir()/reclaim`).
    #[must_use]
    pub fn new(env: &Env, state: impl Into<PathBuf>) -> Self {
        let bin = match env.os {
            Os::Mac => env.home.join(".Trash"),
            Os::Linux => env.data_dir().join("Trash"),
            Os::Windows => PathBuf::new(),
        };
        Self {
            os: env.os,
            home: env.home.clone(),
            bin,
            state: state.into(),
        }
    }

    /// This user's Trash, with the journal in `reclaim/` of the app's data folder
    /// ([`yardmaster_core::config::data_dir`]). `None` without a home or data folder.
    #[must_use]
    pub fn default_location() -> Option<Self> {
        let env = Env::current()?;
        let state = yardmaster_core::config::data_dir()?.join("reclaim");
        Some(Self::new(&env, state))
    }

    /// The journal file.
    #[must_use]
    pub fn journal(&self) -> PathBuf {
        self.state.join(JOURNAL)
    }

    /// The Trash folder (`~/.Trash`, `~/.local/share/Trash`); empty on Windows.
    #[must_use]
    pub fn bin(&self) -> &Path {
        &self.bin
    }

    /// Starts a batch. Nothing is written until an item moves.
    #[must_use]
    pub fn batch(&self) -> BatchWriter<'_> {
        let at_ms = now_ms();
        let n = BATCHES.fetch_add(1, Ordering::Relaxed);
        BatchWriter {
            trash: self,
            id: format!("{at_ms}-{}-{n}", std::process::id()),
            at_ms,
            next: 0,
        }
    }

    /// Every batch in the journal, newest first, with each item's state now; and the
    /// problems found reading it (unreadable lines are skipped, never guessed at).
    #[must_use]
    pub fn batches(&self) -> (Vec<TrashBatch>, Vec<String>) {
        let (lines, problems) = self.read_journal();
        (self.build_batches(&lines), problems)
    }

    fn build_batches(&self, lines: &[Line]) -> Vec<TrashBatch> {
        let mut restored: HashMap<(String, u32), u64> = HashMap::new();
        let mut moved: BTreeMap<(String, u32), Vec<Moved>> = BTreeMap::new();
        for line in lines {
            match line {
                Line::Moved(m) => moved
                    .entry((m.batch.clone(), m.item))
                    .or_default()
                    .push(m.as_ref().clone()),
                Line::Restored { batch, item, at_ms } => {
                    restored.insert((batch.clone(), *item), *at_ms);
                }
            }
        }
        let in_bin = self.recycle_bin_listing(&moved);
        let mut batches: BTreeMap<String, TrashBatch> = BTreeMap::new();
        for ((batch, item), paths) in moved {
            let Some(first) = paths.first() else { continue };
            let state = match restored.get(&(batch.clone(), item)) {
                Some(&at_ms) => ItemState::Restored { at_ms },
                None => self.state_of(&paths, in_bin.as_deref()),
            };
            let entry = batches.entry(batch.clone()).or_insert_with(|| TrashBatch {
                id: batch.clone(),
                at_ms: first.at_ms,
                bytes_in_trash: 0,
                items: Vec::new(),
            });
            let bytes = paths.iter().map(|p| p.bytes).sum();
            if matches!(state, ItemState::InTrash | ItemState::Unknown) {
                entry.bytes_in_trash += bytes;
            }
            entry.items.push(TrashedItem {
                batch,
                item,
                what: first.what.clone(),
                label: first.label.clone(),
                bytes,
                paths: paths
                    .iter()
                    .map(|p| TrashedPath {
                        original: p.original.clone(),
                        trashed: p.trashed.clone(),
                    })
                    .collect(),
                state,
            });
        }
        let mut out: Vec<TrashBatch> = batches.into_values().collect();
        out.sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then_with(|| b.id.cmp(&a.id)));
        out
    }

    /// Puts the items of `batch` (or only item `item`) back where they were. An item
    /// comes back completely or stays in the Trash; nothing that exists is overwritten.
    ///
    /// # Errors
    ///
    /// When `batch` is not a batch id, the journal has no such batch, or `item` does not
    /// match any item in that batch.
    pub fn restore(&self, batch: &str, item: Option<u32>) -> io::Result<RestoreReport> {
        if !is_batch_id(batch) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{batch} is not a batch id"),
            ));
        }
        let (lines, _) = self.read_journal();
        let batches = self.build_batches(&lines);
        let Some(found) = batches.into_iter().find(|b| b.id == batch) else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("no batch {batch} in the Trash journal"),
            ));
        };
        let selected: Vec<&TrashedItem> = found
            .items
            .iter()
            .filter(|i| item.is_none_or(|n| n == i.item))
            .collect();
        if let Some(n) = item {
            if selected.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("no item {n} in batch {batch}"),
                ));
            }
        }
        let mut report = RestoreReport::default();
        for it in selected {
            match it.state {
                ItemState::Restored { .. } => {
                    report
                        .skipped
                        .push((it.label.clone(), "already put back".to_owned()));
                    continue;
                }
                ItemState::Gone => {
                    report.skipped.push((
                        it.label.clone(),
                        "no longer in the Trash (emptied or moved)".to_owned(),
                    ));
                    continue;
                }
                ItemState::InTrash | ItemState::Unknown => {}
            }
            let paths: Vec<&Moved> = lines
                .iter()
                .filter_map(|l| match l {
                    Line::Moved(m) if m.batch == it.batch && m.item == it.item => Some(m.as_ref()),
                    _ => None,
                })
                .collect();
            match self.put_back_item(&paths) {
                Ok(()) => {
                    let line = Line::Restored {
                        batch: it.batch.clone(),
                        item: it.item,
                        at_ms: now_ms(),
                    };
                    if let Err(err) = self.append(&[line]) {
                        report.failed.push((
                            it.label.clone(),
                            format!("put back, but the journal could not record it: {err}"),
                        ));
                    } else {
                        report.restored.push((it.label.clone(), it.bytes));
                    }
                }
                Err(err) => report.failed.push((it.label.clone(), err)),
            }
        }
        Ok(report)
    }

    // -----------------------------------------------------------------------------
    // Moving
    // -----------------------------------------------------------------------------

    /// Paths the mover never touches, whatever a plan says.
    fn forbidden(&self, path: &Path) -> Option<String> {
        if !path.is_absolute() {
            return Some("not an absolute path".to_owned());
        }
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Some("the path has `..` in it".to_owned());
        }
        if path.parent().is_none() || self.home.starts_with(path) {
            return Some("the home folder or a folder above it".to_owned());
        }
        if !self.bin.as_os_str().is_empty()
            && (path.starts_with(&self.bin) || self.bin.starts_with(path))
        {
            return Some("the Trash itself".to_owned());
        }
        if path.starts_with(&self.state) || self.state.starts_with(path) {
            return Some("Yardmaster's own records".to_owned());
        }
        None
    }

    /// Moves one path into the Trash and checks that it left. Returns where it went,
    /// the `.trashinfo` on Linux, and what identifies it there.
    fn move_one(&self, path: &Path) -> Result<Landed, String> {
        if let Some(why) = self.forbidden(path) {
            return Err(format!("{}: refused ({why})", path.display()));
        }
        let name = path
            .file_name()
            .ok_or_else(|| format!("{}: no file name", path.display()))?;
        let result = match self.os {
            Os::Mac => self.move_mac(path, name).map(|to| (Some(to), None)),
            Os::Linux => self
                .move_freedesktop(path, name)
                .map(|(to, info)| (Some(to), Some(info))),
            Os::Windows => move_recycle_bin(path).map(|()| (None, None)),
        };
        let moved = result.map_err(|err| describe(path, &err))?;
        if !is_gone(path) {
            return Err(format!(
                "{}: still there after the move to the Trash",
                path.display()
            ));
        }
        let mut ident = None;
        if let (Some(to), _) = &moved {
            // macOS may refuse to look into the Trash (privacy settings); the source is
            // gone and the rename succeeded, which is what matters.
            match fs::symlink_metadata(to) {
                Ok(meta) => ident = Ident::of(&meta),
                Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {}
                Err(err) => {
                    return Err(format!(
                        "{}: not found in the Trash after the move ({err})",
                        path.display()
                    ))
                }
            }
        }
        Ok(Landed {
            trashed: moved.0,
            info: moved.1,
            ident,
        })
    }

    fn move_mac(&self, path: &Path, name: &std::ffi::OsStr) -> io::Result<PathBuf> {
        if !self.bin.is_dir() {
            fs::create_dir_all(&self.bin)?;
        }
        for candidate in candidates(name) {
            let to = self.bin.join(&candidate);
            match fs::symlink_metadata(&to) {
                Ok(_) => continue,
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                // Cannot look: take a name that cannot already be there.
                Err(_) => {
                    let to = self.bin.join(unique_name(name));
                    fs::rename(path, &to)?;
                    return Ok(to);
                }
            }
            // A name that appears between the check and the rename would be replaced
            // (an empty folder or a file); the window is microseconds in a folder only
            // the user's own programs write to.
            fs::rename(path, &to)?;
            return Ok(to);
        }
        let to = self.bin.join(unique_name(name));
        fs::rename(path, &to)?;
        Ok(to)
    }

    fn move_freedesktop(
        &self,
        path: &Path,
        name: &std::ffi::OsStr,
    ) -> io::Result<(PathBuf, PathBuf)> {
        let files = self.bin.join("files");
        let info = self.bin.join("info");
        create_private_dir(&self.bin)?;
        create_private_dir(&files)?;
        create_private_dir(&info)?;
        let record = trashinfo(path, now_ms());
        let mut names = candidates(name);
        names.push(unique_name(name));
        for candidate in names {
            let mut info_name = candidate.clone();
            info_name.push(".trashinfo");
            let info_path = info.join(&info_name);
            // Creating the .trashinfo reserves the name (the spec's atomic step).
            let mut file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&info_path)
            {
                Ok(f) => f,
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            };
            let to = files.join(&candidate);
            if fs::symlink_metadata(&to).is_ok() {
                // An orphan without its info file: leave it, try the next name.
                drop(file);
                let _ = fs::remove_file(&info_path);
                continue;
            }
            if let Err(err) = file
                .write_all(record.as_bytes())
                .and_then(|()| file.sync_all())
            {
                drop(file);
                let _ = fs::remove_file(&info_path);
                return Err(err);
            }
            drop(file);
            if let Err(err) = fs::rename(path, &to) {
                let _ = fs::remove_file(&info_path);
                return Err(err);
            }
            return Ok((to, info_path));
        }
        Err(io::Error::other("no free name in the Trash"))
    }

    // -----------------------------------------------------------------------------
    // Putting back
    // -----------------------------------------------------------------------------

    /// Puts every path of one item back, or none: checks all first, then moves, and
    /// moves the ones already back into the Trash again when a later one fails.
    fn put_back_item(&self, paths: &[&Moved]) -> Result<(), String> {
        for m in paths {
            if let Some(why) = self.forbidden(&m.original) {
                return Err(format!("{}: refused ({why})", m.original.display()));
            }
            if !is_gone(&m.original) {
                return Err(format!(
                    "something is at {} now; move it away first",
                    m.original.display()
                ));
            }
            if let Some(t) = &m.trashed {
                if !is_strictly_inside(t, &self.bin) {
                    return Err(format!("{} is not in the Trash", t.display()));
                }
                match found_at(t, m.ident.as_ref()) {
                    Found::Same | Found::Unknown => {}
                    Found::Gone => {
                        return Err(format!("{} is no longer in the Trash", t.display()));
                    }
                    Found::Other => {
                        return Err(format!(
                            "{} in the Trash is not what Yardmaster moved there (the Trash \
                             was emptied and something else has that name now)",
                            t.display()
                        ));
                    }
                }
            }
            if let Some(info) = &m.info {
                if !self.is_valid_info_path(info) {
                    return Err(format!(
                        "{} is not a valid Trash info record",
                        info.display()
                    ));
                }
            }
        }
        let mut back: Vec<&Moved> = Vec::new();
        for m in paths {
            match self.put_back_one(m) {
                Ok(()) => back.push(m),
                Err(err) => {
                    let mut message = err;
                    for done in back.iter().rev() {
                        if let (Some(t), Os::Mac | Os::Linux) = (&done.trashed, self.os) {
                            // Never over something that took its name meanwhile.
                            let again = if is_gone(t) {
                                fs::rename(&done.original, t)
                            } else {
                                Err(io::Error::from(io::ErrorKind::AlreadyExists))
                            };
                            if let Err(again) = again {
                                let _ = write!(
                                    message,
                                    "; {} stays back at its place ({again})",
                                    done.original.display()
                                );
                            }
                        }
                    }
                    return Err(message);
                }
            }
        }
        // The freedesktop record goes once the item is back.
        for m in paths {
            if let Some(info) = &m.info {
                if self.is_valid_info_path(info) {
                    let _ = fs::remove_file(info);
                }
            }
        }
        Ok(())
    }

    fn is_valid_info_path(&self, info: &Path) -> bool {
        if self.os == Os::Linux {
            is_strictly_inside(info, &self.bin.join("info"))
                && info.extension().is_some_and(|e| e == "trashinfo")
        } else {
            is_strictly_inside(info, &self.bin)
        }
    }

    /// Puts one path back. Never over something that is at its place now (a rename
    /// would replace a file or an empty folder there).
    fn put_back_one(&self, m: &Moved) -> Result<(), String> {
        if !is_gone(&m.original) {
            return Err(format!(
                "something is at {} now; move it away first",
                m.original.display()
            ));
        }
        if let Some(parent) = m.original.parent() {
            fs::create_dir_all(parent).map_err(|err| describe(parent, &err))?;
        }
        match (self.os, &m.trashed) {
            (Os::Mac | Os::Linux, Some(from)) => {
                fs::rename(from, &m.original).map_err(|err| {
                    if err.kind() == io::ErrorKind::PermissionDenied && self.os == Os::Mac {
                        format!(
                            "macOS did not let Yardmaster take {} out of the Trash; drag it \
                             from the Trash back to {}",
                            from.file_name().map_or_else(
                                || from.display().to_string(),
                                |n| n.to_string_lossy().into_owned()
                            ),
                            m.original
                                .parent()
                                .map_or_else(String::new, |p| p.display().to_string())
                        )
                    } else {
                        describe(from, &err)
                    }
                })?;
            }
            (Os::Windows, _) => restore_recycle_bin(m)?,
            (_, None) => return Err("the journal does not say where it went".to_owned()),
        }
        if is_gone(&m.original) {
            return Err(format!("{} is not back", m.original.display()));
        }
        Ok(())
    }

    // -----------------------------------------------------------------------------
    // Journal
    // -----------------------------------------------------------------------------

    fn read_journal(&self) -> (Vec<Line>, Vec<String>) {
        let text = match fs::read_to_string(self.journal()) {
            Ok(t) => t,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return (Vec::new(), Vec::new()),
            Err(err) => return (Vec::new(), vec![format!("cannot read the journal: {err}")]),
        };
        let mut lines = Vec::new();
        let mut bad = 0usize;
        for raw in text.lines().filter(|l| !l.trim().is_empty()) {
            match serde_json::from_str::<Line>(raw) {
                Ok(line) => lines.push(line),
                Err(_) => bad += 1,
            }
        }
        let problems = if bad == 0 {
            Vec::new()
        } else {
            vec![format!(
                "{bad} unreadable lines in the journal were skipped"
            )]
        };
        (lines, problems)
    }

    /// Appends `lines` in one write and syncs. Owner-only on Unix. When an earlier
    /// write stopped halfway (the file does not end in a newline), the new lines start
    /// on a line of their own, so only that broken line is lost.
    fn append(&self, lines: &[Line]) -> io::Result<()> {
        create_private_dir(&self.state)?;
        let mut text = String::new();
        if !ends_with_newline(&self.journal())? {
            text.push('\n');
        }
        for line in lines {
            text.push_str(&serde_json::to_string(line).map_err(io::Error::other)?);
            text.push('\n');
        }
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(self.journal())?;
        file.write_all(text.as_bytes())?;
        file.sync_data()
    }

    fn state_of(&self, paths: &[Moved], in_bin: Option<&[(PathBuf, i64)]>) -> ItemState {
        if self.os == Os::Windows {
            let Some(list) = in_bin else {
                return ItemState::Unknown;
            };
            let mut unknown = false;
            for p in paths {
                let found = list
                    .iter()
                    .filter(|(orig, _)| *orig == p.original)
                    .map(|(_, deleted)| bin_match(p, *deleted))
                    .max();
                match found {
                    Some(BinMatch::Yes) => {}
                    Some(BinMatch::Maybe) => unknown = true,
                    Some(BinMatch::No) | None => return ItemState::Gone,
                }
            }
            return if unknown {
                ItemState::Unknown
            } else {
                ItemState::InTrash
            };
        }
        let mut unknown = false;
        for p in paths {
            let Some(t) = &p.trashed else {
                return ItemState::Unknown;
            };
            match found_at(t, p.ident.as_ref()) {
                Found::Same => {}
                // Emptied, or another item took its name: either way it is not there.
                Found::Gone | Found::Other => return ItemState::Gone,
                Found::Unknown => unknown = true,
            }
        }
        if unknown {
            ItemState::Unknown
        } else {
            ItemState::InTrash
        }
    }

    /// Windows: the original paths and deletion times of everything in the Recycle Bin,
    /// read once.
    #[allow(clippy::unused_self)] // Same shape on every OS; only Windows asks the bin.
    fn recycle_bin_listing(
        &self,
        moved: &BTreeMap<(String, u32), Vec<Moved>>,
    ) -> Option<Vec<(PathBuf, i64)>> {
        if self.os != Os::Windows || moved.is_empty() {
            return None;
        }
        list_recycle_bin()
    }
}

/// Where one moved path landed.
struct Landed {
    trashed: Option<PathBuf>,
    info: Option<PathBuf>,
    ident: Option<Ident>,
}

/// Moves the items of one batch. Made by [`Trash::batch`]; used only by the planners'
/// execute steps (`clean::clean_safely`, `prune_safely` in `yardmaster-agents`), after
/// they have checked each item again.
#[derive(Debug)]
pub struct BatchWriter<'a> {
    trash: &'a Trash,
    id: String,
    at_ms: u64,
    next: u32,
}

impl BatchWriter<'_> {
    /// The batch id.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Whether any item moved.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.next == 0
    }

    /// Moves one item (its paths, main one first, each with its size in bytes) into the
    /// Trash and records it. All paths move or none: on any failure the ones already
    /// moved come back, and the error says what stayed where.
    ///
    /// # Errors
    ///
    /// A message naming the path that could not move, or the journal write that failed.
    pub fn move_item(
        &mut self,
        what: &str,
        label: &str,
        paths: &[(PathBuf, u64)],
    ) -> Result<(), String> {
        if paths.is_empty() {
            return Err("nothing to move".to_owned());
        }
        let item = self.next;
        let mut done: Vec<Moved> = Vec::new();
        for (path, bytes) in paths {
            match self.trash.move_one(path) {
                Ok(Landed {
                    trashed,
                    info,
                    ident,
                }) => done.push(Moved {
                    batch: self.id.clone(),
                    item,
                    at_ms: self.at_ms,
                    moved_ms: Some(now_ms()),
                    what: what.to_owned(),
                    label: label.to_owned(),
                    original: path.clone(),
                    trashed,
                    info,
                    ident,
                    bytes: *bytes,
                }),
                Err(err) => return Err(self.undo(&done, err)),
            }
        }
        let lines: Vec<Line> = done
            .iter()
            .cloned()
            .map(|m| Line::Moved(Box::new(m)))
            .collect();
        if let Err(err) = self.trash.append(&lines) {
            return Err(self.undo(
                &done,
                format!("the Trash journal could not be written ({err})"),
            ));
        }
        self.next += 1;
        Ok(())
    }

    /// Moves `done` back; returns `error` with anything that could not come back.
    fn undo(&self, done: &[Moved], error: String) -> String {
        let mut message = error;
        for m in done.iter().rev() {
            if let Err(err) = self.trash.put_back_one(m) {
                let _ = write!(
                    message,
                    "; {} stays in the Trash ({err})",
                    m.original.display()
                );
            } else if let Some(info) = &m.info {
                let _ = fs::remove_file(info);
            }
        }
        message
    }
}

// ---------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------

/// `name`, then `stem 2.ext` … `stem 99.ext`, the way Finder names duplicates.
fn candidates(name: &std::ffi::OsStr) -> Vec<std::ffi::OsString> {
    let text = name.to_string_lossy();
    let (stem, ext) = match text.rfind('.') {
        Some(dot) if dot > 0 => (&text[..dot], &text[dot..]),
        _ => (&text[..], ""),
    };
    let mut out = vec![name.to_os_string()];
    out.extend((2..100).map(|n| format!("{stem} {n}{ext}").into()));
    out
}

/// A name that cannot already be in the Trash: `name <unix ms>-<pid>-<n>`.
fn unique_name(name: &std::ffi::OsStr) -> std::ffi::OsString {
    let n = BATCHES.fetch_add(1, Ordering::Relaxed);
    let mut out = name.to_os_string();
    out.push(format!(" {}-{}-{n}", now_ms(), std::process::id()));
    out
}

/// Whether the file at `path` is missing, empty, or ends in a newline.
fn ends_with_newline(path: &Path) -> io::Result<bool> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut file = match fs::File::open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(err) => return Err(err),
    };
    if file.metadata()?.len() == 0 {
        return Ok(true);
    }
    file.seek(SeekFrom::End(-1))?;
    let mut last = [0u8; 1];
    file.read_exact(&mut last)?;
    Ok(last[0] == b'\n')
}

/// Whether `path` is an absolute, `..`-free descendant strictly inside `root`.
fn is_strictly_inside(path: &Path, root: &Path) -> bool {
    !root.as_os_str().is_empty()
        && path.is_absolute()
        && !path.components().any(|c| matches!(c, Component::ParentDir))
        && path.starts_with(root)
        && path != root
        && !follows_a_link(path, root)
}

/// Whether a folder between `root` and `path` is a symlink. A journal is a file a user
/// can edit, so a record pointing through a link would take `remove_file` or a rename
/// outside the Trash. The last component may be a link: a trashed item can be one, and
/// renaming or removing a link moves the link, never what it points to. Checked with
/// `symlink_metadata`, which does not follow.
fn follows_a_link(path: &Path, root: &Path) -> bool {
    let Ok(rest) = path.strip_prefix(root) else {
        return true;
    };
    let parts: Vec<_> = rest.components().collect();
    let mut at = root.to_path_buf();
    for part in parts.iter().take(parts.len().saturating_sub(1)) {
        at.push(part);
        if fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
            return true;
        }
    }
    false
}

fn is_gone(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(err) if err.kind() == io::ErrorKind::NotFound)
}

/// An error message for `path`; error 18 is `EXDEV` on macOS and Linux (the rename
/// crossed volumes).
fn describe(path: &Path, err: &io::Error) -> String {
    if err.raw_os_error() == Some(18) && cfg!(unix) {
        format!(
            "{} is on another volume than your home folder; Yardmaster moves only items on \
             the home volume to the Trash",
            path.display()
        )
    } else {
        format!("{}: {err}", path.display())
    }
}

fn create_private_dir(dir: &Path) -> io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn is_batch_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_digit() || b == b'-')
}

/// A freedesktop `.trashinfo` record. The spec asks for local time; without a time zone
/// database this writes UTC, which file managers show shifted by the offset.
fn trashinfo(path: &Path, at_ms: u64) -> String {
    format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        percent_encode(path),
        iso_seconds(at_ms / 1000)
    )
}

/// Percent-encodes everything but unreserved characters and `/` (RFC 3986), as the
/// Trash spec asks.
fn percent_encode(path: &Path) -> String {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = path.to_string_lossy().into_owned().into_bytes();
    let mut out = String::with_capacity(bytes.len());
    for b in bytes {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// `YYYY-MM-DDThh:mm:ss` for Unix seconds (UTC), via the days-to-civil algorithm.
fn iso_seconds(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

#[cfg(windows)]
fn move_recycle_bin(path: &Path) -> io::Result<()> {
    trash::delete(path).map_err(|err| io::Error::other(err.to_string()))
}

#[cfg(not(windows))]
fn move_recycle_bin(_path: &Path) -> io::Result<()> {
    Err(io::Error::other("the Recycle Bin exists only on Windows"))
}

/// How a Recycle Bin entry with the same original path relates to a journal record,
/// worst to best.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum BinMatch {
    /// Deleted at another time: not the path Yardmaster moved.
    No,
    /// A record from before per-path times were kept, and an entry deleted after its
    /// batch's first two minutes: it may be the one (a long batch) or a later deletion.
    Maybe,
    /// Deleted within two minutes of when the path moved.
    Yes,
}

/// Whether a Recycle Bin entry deleted at `deleted` (Unix s) is the path `m` recorded.
fn bin_match(m: &Moved, deleted: i64) -> BinMatch {
    let secs = |ms: u64| i64::try_from(ms / 1000).unwrap_or(i64::MAX);
    match m.moved_ms {
        Some(ms) if deleted.abs_diff(secs(ms)) <= 120 => BinMatch::Yes,
        None if deleted.abs_diff(secs(m.at_ms)) <= 120 => BinMatch::Yes,
        None if deleted > secs(m.at_ms) => BinMatch::Maybe,
        Some(_) | None => BinMatch::No,
    }
}

/// Puts one path back from the Recycle Bin: the entry with the same original path that
/// was deleted within two minutes of when the path moved, the closest one among several.
/// An entry that only may be it ([`BinMatch::Maybe`]) is never restored: it could be a
/// later deletion of the same path, so the user picks it in the Recycle Bin instead.
#[cfg(windows)]
fn restore_recycle_bin(m: &Moved) -> Result<(), String> {
    let items = trash::os_limited::list().map_err(|err| err.to_string())?;
    let at = i64::try_from(m.moved_ms.unwrap_or(m.at_ms) / 1000).unwrap_or(i64::MAX);
    let mut unsure = false;
    let mut best = None;
    for item in items
        .into_iter()
        .filter(|i| i.original_path() == m.original)
    {
        match bin_match(m, item.time_deleted) {
            BinMatch::Yes => best = closer(best, item, at),
            BinMatch::Maybe => unsure = true,
            BinMatch::No => {}
        }
    }
    match best {
        Some(item) => trash::os_limited::restore_all([item]).map_err(|err| err.to_string()),
        None if unsure => Err(
            "cannot tell which Recycle Bin entry this is; restore it from the Recycle Bin"
                .to_owned(),
        ),
        None => Err("no longer in the Recycle Bin".to_owned()),
    }
}

/// The one of `best` and `item` deleted closer to `at` (Unix s).
#[cfg(windows)]
fn closer(
    best: Option<trash::TrashItem>,
    item: trash::TrashItem,
    at: i64,
) -> Option<trash::TrashItem> {
    match best {
        Some(b) if b.time_deleted.abs_diff(at) <= item.time_deleted.abs_diff(at) => Some(b),
        _ => Some(item),
    }
}

#[cfg(not(windows))]
fn restore_recycle_bin(_m: &Moved) -> Result<(), String> {
    Err("the Recycle Bin exists only on Windows".to_owned())
}

#[cfg(windows)]
fn list_recycle_bin() -> Option<Vec<(PathBuf, i64)>> {
    trash::os_limited::list().ok().map(|items| {
        items
            .iter()
            .map(|i| (i.original_path(), i.time_deleted))
            .collect()
    })
}

#[cfg(not(windows))]
fn list_recycle_bin() -> Option<Vec<(PathBuf, i64)>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(os: Os) -> (tempfile::TempDir, Env, Trash) {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let env = Env::new(&home, os, &[]);
        let trash = Trash::new(&env, tmp.path().join("state"));
        (tmp, env, trash)
    }

    fn file(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_path_through_a_link_is_not_inside_the_bin() {
        let (tmp, _env, trash) = setup(Os::Linux);
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::create_dir_all(&trash.bin).unwrap();
        let link = trash.bin.join("link");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        // A journal is a file a user can edit: a record pointing through a link must
        // not let restore reach outside the bin.
        assert!(!is_strictly_inside(
            &link.join("keep.trashinfo"),
            &trash.bin
        ));
        assert!(is_strictly_inside(
            &trash.bin.join("plain/keep.trashinfo"),
            &trash.bin
        ));
        // An item that is itself a link can still be put back.
        assert!(is_strictly_inside(&link, &trash.bin));
        // `info` as a link is a folder in between, so it is refused.
        let info = trash.bin.join("info");
        std::os::unix::fs::symlink(&outside, &info).unwrap();
        assert!(!is_strictly_inside(&info.join("x.trashinfo"), &trash.bin));
    }

    #[test]
    fn mac_moves_into_dot_trash_and_restores() {
        let (_tmp, env, trash) = setup(Os::Mac);
        let cache = env.home.join(".npm/_cacache");
        file(&cache.join("a"), "aaaa");
        let mut batch = trash.batch();
        batch
            .move_item("npm-cache", "npm cache", &[(cache.clone(), 4)])
            .unwrap();
        assert!(!cache.exists());
        assert!(env.home.join(".Trash/_cacache/a").is_file());

        let (batches, problems) = trash.batches();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].items[0].state, ItemState::InTrash);
        assert_eq!(batches[0].bytes_in_trash, 4);

        let report = trash.restore(&batches[0].id, None).unwrap();
        assert_eq!(report.restored, vec![("npm cache".to_owned(), 4)]);
        assert_eq!(fs::read_to_string(cache.join("a")).unwrap(), "aaaa");
        let (batches, _) = trash.batches();
        assert!(matches!(
            batches[0].items[0].state,
            ItemState::Restored { .. }
        ));
        assert_eq!(batches[0].bytes_in_trash, 0);

        // A second restore skips it.
        let again = trash.restore(&batches[0].id, None).unwrap();
        assert!(again.restored.is_empty(), "{:?}", again.restored);
        assert_eq!(again.skipped.len(), 1);
    }

    #[test]
    fn duplicate_names_get_finder_numbers() {
        let (_tmp, env, trash) = setup(Os::Mac);
        file(&env.home.join(".Trash/Cache"), "old");
        file(&env.home.join(".Trash/x.log"), "old");
        let a = env.home.join("a/Cache");
        let b = env.home.join("b/x.log");
        file(&a.join("f"), "new");
        file(&b, "new");
        let mut batch = trash.batch();
        batch.move_item("t", "a", &[(a, 3)]).unwrap();
        batch.move_item("t", "b", &[(b, 3)]).unwrap();
        assert!(env.home.join(".Trash/Cache 2/f").is_file());
        assert!(env.home.join(".Trash/x 2.log").is_file());
        assert_eq!(
            fs::read_to_string(env.home.join(".Trash/Cache")).unwrap(),
            "old"
        );
    }

    #[test]
    fn an_item_moves_completely_or_not_at_all() {
        let (_tmp, env, trash) = setup(Os::Mac);
        let avd = env.home.join(".android/avd/Pixel.avd");
        let ini = env.home.join(".android/avd/Pixel.ini");
        let missing = env.home.join(".android/avd/missing");
        file(&avd.join("disk.img"), "img");
        file(&ini, "ini");
        let mut batch = trash.batch();
        let err = batch
            .move_item(
                "android-avds",
                "Pixel",
                &[(avd.clone(), 3), (ini.clone(), 3), (missing, 0)],
            )
            .unwrap_err();
        assert!(err.contains("missing"), "{err}");
        assert!(avd.join("disk.img").is_file());
        assert!(ini.is_file());
        assert!(batch.is_empty(), "{batch:?}");
        let found = trash.batches().0;
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn restore_never_overwrites() {
        let (_tmp, env, trash) = setup(Os::Mac);
        let dir = env.home.join("Library/Caches/go-build");
        file(&dir.join("x"), "1");
        let mut batch = trash.batch();
        batch
            .move_item("go-build-cache", "Go", &[(dir.clone(), 1)])
            .unwrap();
        let id = batch.id().to_owned();
        file(&dir.join("new"), "2");
        let report = trash.restore(&id, None).unwrap();
        assert!(report.restored.is_empty(), "{:?}", report.restored);
        assert!(report.failed[0].1.contains("something is at"));
        assert!(env.home.join(".Trash/go-build/x").is_file());
        assert!(dir.join("new").is_file());
    }

    #[test]
    fn emptied_items_read_as_gone() {
        let (_tmp, env, trash) = setup(Os::Mac);
        let dir = env.home.join("x");
        file(&dir.join("f"), "1");
        let mut batch = trash.batch();
        batch.move_item("t", "x", &[(dir, 1)]).unwrap();
        fs::remove_dir_all(env.home.join(".Trash/x")).unwrap();
        let (batches, _) = trash.batches();
        assert_eq!(batches[0].items[0].state, ItemState::Gone);
        let report = trash.restore(&batches[0].id, None).unwrap();
        assert_eq!(report.skipped.len(), 1);
    }

    #[test]
    fn forbidden_paths_are_refused() {
        let (tmp, env, trash) = setup(Os::Mac);
        file(&env.home.join(".Trash/old"), "x");
        file(&tmp.path().join("state/trash.jsonl"), "");
        let mut batch = trash.batch();
        for p in [
            env.home.clone(),
            env.home.parent().unwrap().to_path_buf(),
            PathBuf::from("/"),
            PathBuf::from("relative/path"),
            env.home.join("a/../b"),
            env.home.join(".Trash"),
            env.home.join(".Trash/old"),
            tmp.path().join("state"),
        ] {
            let err = batch.move_item("t", "x", &[(p.clone(), 0)]).unwrap_err();
            assert!(err.contains("refused"), "{}: {err}", p.display());
        }
        assert!(env.home.is_dir());
        assert!(env.home.join(".Trash/old").is_file());
    }

    #[test]
    #[cfg(unix)]
    fn links_move_as_links() {
        let (_tmp, env, trash) = setup(Os::Mac);
        let target = env.home.join("keep");
        file(&target.join("f"), "precious");
        let link = env.home.join("cache-link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let mut batch = trash.batch();
        batch.move_item("t", "link", &[(link.clone(), 0)]).unwrap();
        assert!(fs::symlink_metadata(&link).is_err());
        assert_eq!(fs::read_to_string(target.join("f")).unwrap(), "precious");
    }

    #[test]
    #[cfg(unix)]
    fn linux_uses_freedesktop_files_and_info() {
        let (_tmp, env, trash) = setup(Os::Linux);
        let dir = env.home.join(".cache/pip");
        file(&dir.join("wheel"), "w");
        let mut batch = trash.batch();
        batch
            .move_item("pip-cache", "pip cache", &[(dir.clone(), 1)])
            .unwrap();
        let bin = env.home.join(".local/share/Trash");
        assert!(bin.join("files/pip/wheel").is_file());
        let info = fs::read_to_string(bin.join("info/pip.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=/"));
        assert!(info.contains("/.cache/pip\n"));
        assert!(info.contains("DeletionDate=20"));

        // A second item of the same name reserves `pip 2`.
        file(&dir.join("other"), "o");
        batch
            .move_item("pip-cache", "pip cache", &[(dir.clone(), 1)])
            .unwrap();
        assert!(bin.join("files/pip 2/other").is_file());
        assert!(bin.join("info/pip 2.trashinfo").is_file());

        let id = batch.id().to_owned();
        let report = trash.restore(&id, Some(0)).unwrap();
        assert_eq!(report.restored.len(), 1);
        assert!(dir.join("wheel").is_file());
        assert!(!bin.join("info/pip.trashinfo").exists());
        assert!(bin.join("files/pip 2/other").is_file());
    }

    #[test]
    #[cfg(unix)]
    fn journal_is_private_and_tolerates_bad_lines() {
        use std::os::unix::fs::PermissionsExt;
        let (_tmp, env, trash) = setup(Os::Mac);
        let dir = env.home.join("x");
        file(&dir.join("f"), "1");
        trash.batch().move_item("t", "x", &[(dir, 1)]).unwrap();
        let mode = fs::metadata(trash.journal()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let mut f = OpenOptions::new()
            .append(true)
            .open(trash.journal())
            .unwrap();
        f.write_all(b"not json\n").unwrap();
        let (batches, problems) = trash.batches();
        assert_eq!(batches.len(), 1);
        assert_eq!(problems.len(), 1);
    }

    #[test]
    fn another_item_with_the_same_trash_name_is_never_put_back() {
        let (_tmp, env, trash) = setup(Os::Mac);
        let dir = env.home.join("Library/Caches/pip");
        file(&dir.join("wheel"), "mine");
        let mut batch = trash.batch();
        batch
            .move_item("pip-cache", "pip", &[(dir.clone(), 4)])
            .unwrap();
        let id = batch.id().to_owned();
        // The user empties the Trash; later something else lands there as `pip`.
        fs::remove_dir_all(env.home.join(".Trash/pip")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        file(&env.home.join(".Trash/pip/other"), "not mine");

        let (batches, _) = trash.batches();
        assert_eq!(batches[0].items[0].state, ItemState::Gone);
        assert_eq!(batches[0].bytes_in_trash, 0);
        let report = trash.restore(&id, None).unwrap();
        assert!(report.restored.is_empty(), "{:?}", report.restored);
        assert_eq!(report.skipped.len(), 1);
        assert!(!dir.exists());
        assert!(env.home.join(".Trash/pip/other").is_file());
    }

    #[test]
    fn put_back_refuses_a_replaced_path_even_when_asked_directly() {
        let (_tmp, env, trash) = setup(Os::Mac);
        let dir = env.home.join("x");
        file(&dir.join("f"), "1");
        let mut batch = trash.batch();
        batch.move_item("t", "x", &[(dir.clone(), 1)]).unwrap();
        let (lines, _) = trash.read_journal();
        let Some(Line::Moved(m)) = lines.into_iter().next() else {
            panic!("no moved line");
        };
        assert!(m.ident.is_some());
        fs::remove_dir_all(env.home.join(".Trash/x")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        file(&env.home.join(".Trash/x/g"), "2");
        let err = trash.put_back_item(&[&m]).unwrap_err();
        assert!(err.contains("not what Yardmaster moved"), "{err}");
        assert!(!dir.exists());
    }

    #[test]
    fn old_journal_lines_without_ident_still_restore() {
        let (_tmp, env, trash) = setup(Os::Mac);
        let dir = env.home.join("x");
        file(&dir.join("f"), "1");
        trash
            .batch()
            .move_item("t", "x", &[(dir.clone(), 1)])
            .unwrap();
        // Rewrite the journal the way it looked before `ident` existed.
        let text = fs::read_to_string(trash.journal()).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        value.as_object_mut().unwrap().remove("ident");
        fs::write(trash.journal(), format!("{value}\n")).unwrap();
        let (batches, problems) = trash.batches();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(batches[0].items[0].state, ItemState::InTrash);
        let report = trash.restore(&batches[0].id, None).unwrap();
        assert_eq!(report.restored.len(), 1);
        assert!(dir.join("f").is_file());
    }

    #[test]
    fn a_half_written_journal_line_does_not_swallow_the_next_item() {
        let (_tmp, env, trash) = setup(Os::Mac);
        let a = env.home.join("a");
        let b = env.home.join("b");
        file(&a.join("f"), "1");
        file(&b.join("f"), "2");
        trash.batch().move_item("t", "a", &[(a, 1)]).unwrap();
        // A write that stopped halfway: no newline at the end.
        let mut f = OpenOptions::new()
            .append(true)
            .open(trash.journal())
            .unwrap();
        f.write_all(br#"{"op":"moved","batch":"1-2"#).unwrap();
        drop(f);
        trash
            .batch()
            .move_item("t", "b", &[(b.clone(), 1)])
            .unwrap();
        let (batches, problems) = trash.batches();
        assert_eq!(problems.len(), 1, "only the broken line is lost");
        let labels: Vec<&str> = batches
            .iter()
            .flat_map(|x| x.items.iter().map(|i| i.label.as_str()))
            .collect();
        assert!(labels.contains(&"a") && labels.contains(&"b"), "{labels:?}");
        let id = batches
            .iter()
            .find(|x| x.items[0].label == "b")
            .unwrap()
            .id
            .clone();
        assert_eq!(trash.restore(&id, None).unwrap().restored.len(), 1);
        assert!(b.join("f").is_file());
    }

    #[test]
    fn a_failed_journal_write_puts_the_item_back() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let env = Env::new(&home, Os::Mac, &[]);
        // The state folder is a file: the journal cannot be written.
        let state = tmp.path().join("state");
        fs::write(&state, "").unwrap();
        let trash = Trash::new(&env, &state);
        let dir = home.join("x");
        file(&dir.join("f"), "1");
        let err = trash
            .batch()
            .move_item("t", "x", &[(dir.clone(), 1)])
            .unwrap_err();
        assert!(err.contains("journal"), "{err}");
        assert!(dir.join("f").is_file());
        assert!(!home.join(".Trash/x").exists());
    }

    #[test]
    fn putting_back_never_replaces_what_is_there_now() {
        let (_tmp, env, trash) = setup(Os::Mac);
        let original = env.home.join("cache.db");
        file(&original, "old");
        let mut batch = trash.batch();
        batch
            .move_item("t", "db", &[(original.clone(), 3)])
            .unwrap();
        let (lines, _) = trash.read_journal();
        let Some(Line::Moved(m)) = lines.into_iter().next() else {
            panic!("no moved line");
        };
        // Something new appears at the old place, as it could during an undo.
        file(&original, "new");
        let err = trash.put_back_one(&m).unwrap_err();
        assert!(err.contains("something is at"), "{err}");
        assert_eq!(fs::read_to_string(&original).unwrap(), "new");
        assert_eq!(
            fs::read_to_string(env.home.join(".Trash/cache.db")).unwrap(),
            "old"
        );
    }

    #[test]
    fn ident_compares_only_known_parts() {
        let full = Ident {
            dev: Some(1),
            ino: Some(2),
            born_ns: Some(3),
        };
        assert!(full.matches(&full));
        assert!(!full.matches(&Ident {
            ino: Some(9),
            ..full
        }));
        assert!(full.matches(&Ident {
            born_ns: None,
            ..full
        }));
        let nothing = Ident {
            dev: None,
            ino: None,
            born_ns: None,
        };
        assert!(!full.matches(&nothing));
    }

    #[test]
    fn batch_ids_are_checked() {
        let (_tmp, _env, trash) = setup(Os::Mac);
        assert!(trash.restore("../x", None).is_err());
        assert!(trash.restore("", None).is_err());
        assert!(trash.restore("123-4-5", None).is_err()); // well formed, not there
    }

    #[test]
    fn restore_returns_not_found_for_unknown_item_index() {
        let (_tmp, env, trash) = setup(Os::Mac);
        let dir = env.home.join("cache");
        file(&dir.join("a"), "1");
        let mut batch = trash.batch();
        batch.move_item("t", "cache", &[(dir, 1)]).unwrap();
        let id = batch.id().to_owned();
        let err = trash.restore(&id, Some(99)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn put_back_rejects_traversal_and_invalid_info_paths() {
        let (_tmp, env, trash) = setup(Os::Linux);
        let outside = env.home.join("outside.txt");
        file(&outside, "secret");
        let original = env.home.join("restored");
        let base = Moved {
            batch: "1-2-0".into(),
            item: 0,
            at_ms: 1_000,
            moved_ms: None,
            what: "t".into(),
            label: "x".into(),
            original,
            trashed: Some(trash.bin().join("files/x")),
            info: None,
            ident: None,
            bytes: 1,
        };

        // `..` traversal in trashed path.
        let bad_trashed = Moved {
            trashed: Some(trash.bin().join("files/../../outside.txt")),
            ..base.clone()
        };
        let err = trash.put_back_item(&[&bad_trashed]).unwrap_err();
        assert!(err.contains("not in the Trash"), "{err}");

        // Trashed path equal to the bin itself or relative.
        let equal_bin = Moved {
            trashed: Some(trash.bin().to_path_buf()),
            ..base.clone()
        };
        assert!(trash.put_back_item(&[&equal_bin]).is_err());
        let relative = Moved {
            trashed: Some(PathBuf::from("files/x")),
            ..base.clone()
        };
        assert!(trash.put_back_item(&[&relative]).is_err());

        // Create a real trashed file so `m.info` validation is exercised.
        file(&trash.bin().join("files/x"), "data");

        // `..` traversal in info path.
        let bad_info_dotdot = Moved {
            info: Some(trash.bin().join("info/../../outside.txt")),
            ..base.clone()
        };
        let err = trash.put_back_item(&[&bad_info_dotdot]).unwrap_err();
        assert!(err.contains("not a valid Trash info"), "{err}");
        assert!(outside.is_file(), "outside file must never be removed");

        // Info path outside `info/` or without `.trashinfo` extension on Linux.
        let wrong_dir = Moved {
            info: Some(trash.bin().join("files/x.trashinfo")),
            ..base.clone()
        };
        assert!(trash.put_back_item(&[&wrong_dir]).is_err());
        let wrong_ext = Moved {
            info: Some(trash.bin().join("info/x.txt")),
            ..base
        };
        assert!(trash.put_back_item(&[&wrong_ext]).is_err());
    }

    #[test]
    fn windows_state_of_matches_the_time_the_path_moved() {
        let (_tmp, env, trash) = setup(Os::Windows);
        let orig = env.home.join("cache");
        // The batch began at 1000 s; this path moved ten minutes later.
        let moved = Moved {
            batch: "1-2-0".into(),
            item: 0,
            at_ms: 1_000_000,
            moved_ms: Some(1_600_000),
            what: "t".into(),
            label: "cache".into(),
            original: orig.clone(),
            trashed: None,
            info: None,
            ident: None,
            bytes: 1,
        };
        let state = |deleted: i64| {
            trash.state_of(
                std::slice::from_ref(&moved),
                Some(&[(orig.clone(), deleted)]),
            )
        };
        assert_eq!(state(1650), ItemState::InTrash);
        assert_eq!(state(1000), ItemState::Gone);
        assert_eq!(state(5000), ItemState::Gone);
        assert_eq!(
            trash.state_of(std::slice::from_ref(&moved), Some(&[])),
            ItemState::Gone
        );
        assert_eq!(
            trash.state_of(std::slice::from_ref(&moved), None),
            ItemState::Unknown
        );
    }

    #[test]
    fn windows_state_of_an_old_record_is_unknown_rather_than_gone_when_unsure() {
        let (_tmp, env, trash) = setup(Os::Windows);
        let orig = env.home.join("cache");
        let moved = Moved {
            batch: "1-2-0".into(),
            item: 0,
            at_ms: 1_000_000, // 1000 s
            moved_ms: None,
            what: "t".into(),
            label: "cache".into(),
            original: orig.clone(),
            trashed: None,
            info: None,
            ident: None,
            bytes: 1,
        };
        assert_eq!(
            trash.state_of(std::slice::from_ref(&moved), Some(&[(orig.clone(), 1050)])),
            ItemState::InTrash
        );
        // Deleted long after the batch began: a long batch or a later deletion.
        assert_eq!(
            trash.state_of(std::slice::from_ref(&moved), Some(&[(orig.clone(), 5000)])),
            ItemState::Unknown
        );
        // Deleted before the batch began: not ours.
        assert_eq!(
            trash.state_of(&[moved], Some(&[(orig, 500)])),
            ItemState::Gone
        );
    }

    #[test]
    fn encoding_and_dates() {
        assert_eq!(percent_encode(Path::new("/h/a b/ü%")), "/h/a%20b/%C3%BC%25");
        assert_eq!(iso_seconds(0), "1970-01-01T00:00:00");
        assert_eq!(iso_seconds(1_733_324_400), "2024-12-04T15:00:00");
        assert_eq!(iso_seconds(951_782_400), "2000-02-29T00:00:00");
        let names: Vec<String> = candidates(std::ffi::OsStr::new("a.tar.gz"))
            .iter()
            .take(2)
            .map(|n| n.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.tar.gz", "a.tar 2.gz"]);
    }
}
