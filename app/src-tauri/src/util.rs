//! Shared runtime, atomic file I/O, and cache/plan primitives for `yardmaster-app`.

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use yardmaster_agents::Session;

/// Error message returned when a client tries to apply a stale or already-used preview.
pub const STALE_PREVIEW: &str = "that preview is out of date; review again";

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
static NEXT_PLAN_ID: AtomicU64 = AtomicU64::new(1);

/// Run a blocking operation on Tokio's blocking thread pool, mapping join errors into
/// `String` for Tauri IPC commands.
///
/// # Errors
///
/// Returns the closure's error or the task join error message.
pub(crate) async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

/// Write `bytes` to `path` atomically via a unique sibling temporary file
/// (`.<name>.<pid>-<seq>.tmp`), syncing to disk before renaming, with `0o600`
/// permissions on Unix and best-effort cleanup of the temporary file on any error.
///
/// # Errors
///
/// Returns any directory creation, file write, sync, or rename I/O error.
pub(crate) fn write_atomic_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("tmp");
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{name}.{}-{seq}.tmp", std::process::id()));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    let write_res = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res
}

/// A fresh monotonic plan id: each preview gets one, and only that preview can be applied
/// with it. Never collides across rapid previews in the same millisecond.
#[must_use]
pub fn next_plan_id() -> u64 {
    NEXT_PLAN_ID.fetch_add(1, Ordering::Relaxed)
}

/// Single-slot storage for the latest reviewed dry-run plan, keyed by a monotonic id so
/// applying twice or applying a superseded preview is refused.
pub struct PendingSlot<T>(Mutex<Option<(u64, T)>>);

impl<T> Default for PendingSlot<T> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl<T> PendingSlot<T> {
    /// Keep `plan` under a freshly allocated monotonic id, replacing any earlier preview,
    /// and return that id.
    pub fn put(&self, plan: T) -> u64 {
        let id = next_plan_id();
        self.store(id, plan);
        id
    }

    /// Keep `plan` under `id`, replacing any earlier preview.
    pub fn store(&self, id: u64, plan: T) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some((id, plan));
    }

    /// Take the kept plan when its id is `id`; it is then gone. Any other id leaves it in
    /// place and returns `None`.
    pub fn take(&self, id: u64) -> Option<T> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.take() {
            Some((kept, plan)) if kept == id => Some(plan),
            other => {
                *slot = other;
                None
            }
        }
    }

    /// Take the kept plan when its id is `id`, or return [`STALE_PREVIEW`].
    ///
    /// # Errors
    ///
    /// Returns [`STALE_PREVIEW`] when `id` is not the pending preview.
    pub fn take_or_stale(&self, id: u64) -> Result<T, String> {
        self.take(id).ok_or_else(|| STALE_PREVIEW.to_owned())
    }
}

struct CachedEntry<T> {
    modified_ms: Option<u64>,
    bytes: u64,
    value: Arc<T>,
}

/// Per-session derived cache (`SessionActivity`, `SessionRisks`, …), keyed by row key
/// (`agent:id`) and reused while a session's modification time and size are unchanged.
pub struct SessionDerivedCache<T>(Arc<Mutex<HashMap<String, CachedEntry<T>>>>);

impl<T> Clone for SessionDerivedCache<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Default for SessionDerivedCache<T> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(HashMap::new())))
    }
}

impl<T> SessionDerivedCache<T> {
    /// Derived values for `indices` (into `sessions`): served from the cache when the
    /// session is unchanged, otherwise computed in batch via `compute` and stored.
    /// Returns the resolved values and how many sessions could not be read.
    pub fn read<F>(
        &self,
        sessions: &[Session],
        indices: &[usize],
        compute: F,
    ) -> (Vec<(usize, Arc<T>)>, usize)
    where
        F: FnOnce(&[Session], &[usize]) -> Vec<(usize, Option<T>)>,
    {
        let mut out = Vec::with_capacity(indices.len());
        let mut missing = Vec::new();
        {
            let cache = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            for &i in indices {
                let Some(s) = sessions.get(i) else { continue };
                match cache.get(&crate::sessions::key(s)) {
                    Some(c) if c.modified_ms == s.modified_ms && c.bytes == s.bytes => {
                        out.push((i, Arc::clone(&c.value)));
                    }
                    _ => missing.push(i),
                }
            }
        }
        let mut unreadable = 0;
        let fresh = compute(sessions, &missing);
        let mut cache = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for (i, value) in fresh {
            let (Some(value), Some(s)) = (value, sessions.get(i)) else {
                unreadable += 1;
                continue;
            };
            let value = Arc::new(value);
            cache.insert(
                crate::sessions::key(s),
                CachedEntry {
                    modified_ms: s.modified_ms,
                    bytes: s.bytes,
                    value: Arc::clone(&value),
                },
            );
            out.push((i, value));
        }
        (out, unreadable)
    }

    /// Evict every cached entry whose session key is not in `live_keys`.
    pub fn retain_keys(&self, live_keys: &HashSet<String>) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|k, _| live_keys.contains(k));
    }

    /// Number of entries currently held (for tests).
    #[cfg(test)]
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// True when the cache holds no entries (for tests).
    #[cfg(test)]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use yardmaster_core::Agent;

    use super::*;

    #[test]
    fn write_atomic_private_round_trips_overwrites_and_leaves_no_tmp() {
        let dir = std::env::temp_dir().join(format!("ym-util-atomic-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("sub/state.json");
        write_atomic_private(&path, b"first").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        write_atomic_private(&path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        let entries: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name())
            .collect();
        assert_eq!(entries, vec![std::ffi::OsString::from("state.json")]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pending_slot_allocates_monotonic_ids_and_takes_once() {
        let slot = PendingSlot::<&str>::default();
        let a = slot.put("first");
        let b = slot.put("second");
        assert!(b > a);
        assert_eq!(slot.take(a), None, "superseded id rejected");
        assert_eq!(slot.take_or_stale(a).unwrap_err(), STALE_PREVIEW);
        assert_eq!(slot.take(b), Some("second"));
        assert_eq!(slot.take(b), None, "taken once");
    }

    #[test]
    fn derived_cache_reuses_unchanged_recomputes_changed_and_evicts_deleted() {
        let cache = SessionDerivedCache::<String>::default();
        let mut s1 = Session::new(Agent::Codex, "s1".into(), PathBuf::from("s1"));
        s1.modified_ms = Some(100);
        s1.bytes = 50;
        let mut s2 = Session::new(Agent::ClaudeCode, "s2".into(), PathBuf::from("s2"));
        s2.modified_ms = Some(200);
        s2.bytes = 80;
        let sessions = vec![s1.clone(), s2.clone()];

        let mut calls = 0usize;
        let (got, unreadable) = cache.read(&sessions, &[0, 1], |ss, idxs| {
            calls += idxs.len();
            idxs.iter().map(|&i| (i, Some(ss[i].id.clone()))).collect()
        });
        assert_eq!((got.len(), unreadable, calls, cache.len()), (2, 0, 2, 2));

        // Second read with unchanged mtime/size hits cache.
        let (got, _) = cache.read(&sessions, &[0, 1], |_, idxs| {
            calls += idxs.len();
            Vec::new()
        });
        assert_eq!((got.len(), calls), (2, 2));

        // Mutating s1 triggers recompute of s1 only.
        s1.bytes = 99;
        let sessions2 = vec![s1, s2];
        let (_, _) = cache.read(&sessions2, &[0, 1], |ss, idxs| {
            calls += idxs.len();
            idxs.iter()
                .map(|&i| (i, Some(format!("{}-new", ss[i].id))))
                .collect()
        });
        assert_eq!(calls, 3);

        // Evicting s2 leaves only s1.
        let live: HashSet<String> = [crate::sessions::key(&sessions2[0])].into_iter().collect();
        cache.retain_keys(&live);
        assert_eq!(cache.len(), 1);
    }
}
