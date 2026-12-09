//! Measuring folders: allocated bytes, hard links once, newest change, in parallel.
//!
//! One pool of walker threads measures many items at once: every folder to read is a
//! task tagged with its item, so a few huge caches and many small ones keep all
//! threads busy. Links are never followed (a symlink counts as itself) and a walk
//! never crosses into another file system (a mounted volume inside a cache).
//!
//! Sizes are blocks allocated on disk (`st_blocks * 512`) on Unix, which is what
//! removing a file gives back; sparse VM disks and compressed files report their real
//! footprint. A file with several hard links counts once per item, and frees space only
//! when every link to it is inside the item (pnpm, Bun, and uv link their stores into
//! projects). Windows has no stable inode API in std, so there sizes are file lengths
//! and every file counts as freeing.

use std::collections::{HashMap, VecDeque};
use std::fs::Metadata;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use crate::model::Measure;

/// Walker threads when the caller does not say: the CPU count, between 2 and 8. The
/// walk waits on the file system more than on the CPU, but beyond 8 an SSD gains
/// little and a spinning disk loses.
#[must_use]
pub fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(4, std::num::NonZero::get)
        .clamp(2, 8)
}

/// `f` over every item on up to `threads` threads, results in the items' order. Used
/// for independent per-item work (a project's activity walk, a repository's `git
/// check-ignore`). An item whose thread panicked is done again on this thread, so a
/// panic surfaces here as it would without threads.
pub(crate) fn par_map<T: Sync, R: Send>(
    items: &[T],
    threads: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    if items.len() < 2 || threads < 2 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads.min(items.len()) {
            s.spawn(|| {
                let _ = std::panic::catch_unwind(AssertUnwindSafe(|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let r = f(item);
                    *slots[i].lock().unwrap_or_else(PoisonError::into_inner) = Some(r);
                }));
            });
        }
    });
    slots
        .into_iter()
        .zip(items)
        .map(|(slot, item)| {
            slot.into_inner()
                .unwrap_or_else(PoisonError::into_inner)
                .unwrap_or_else(|| f(item))
        })
        .collect()
}

/// Measures one path (a folder, a file, or a link).
#[must_use]
pub fn measure(path: &Path) -> Measure {
    measure_all(&[vec![path.to_path_buf()]], 0)
        .pop()
        .unwrap_or_default()
}

/// Measures every item (a list of paths that belong together) in one parallel walk;
/// the result has one [`Measure`] per item, in order. `threads` 0 picks
/// [`default_threads`]. Missing paths measure as zero.
#[must_use]
pub fn measure_all(items: &[Vec<PathBuf>], threads: usize) -> Vec<Measure> {
    let threads = if threads == 0 {
        default_threads()
    } else {
        threads
    };
    let mut seed = Acc::new(items.len());
    let mut tasks = VecDeque::new();
    for (item, paths) in items.iter().enumerate() {
        for path in paths {
            let Ok(meta) = std::fs::symlink_metadata(path) else {
                continue;
            };
            seed.count(item, &meta);
            if meta.is_dir() {
                tasks.push_back(Task {
                    item,
                    dir: path.clone(),
                    dev: dev_of(&meta),
                });
            }
        }
    }
    if tasks.is_empty() {
        return seed.finish();
    }
    let queue = Queue {
        state: Mutex::new(QueueState {
            pending: tasks.len(),
            tasks,
        }),
        ready: Condvar::new(),
    };
    let accs: Vec<Acc> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut acc = Acc::new(items.len());
                    while let Some(task) = queue.next() {
                        // A panic while reading one folder must still finish its task,
                        // or the pending count never reaches zero and every thread waits
                        // forever. That folder counts as unreadable (so a clean refuses
                        // its item); the rest is kept.
                        let found = std::panic::catch_unwind(AssertUnwindSafe(|| {
                            walk_one(&task, &mut acc)
                        }))
                        .unwrap_or_else(|_| {
                            acc.per[task.item].unreadable += 1;
                            Vec::new()
                        });
                        queue.finish(found);
                    }
                    acc
                })
            })
            .collect();
        // `join` fails only if a panic escaped the guarded loop (not expected); that
        // walker's counts are then lost and the others still report.
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut all = seed;
    for acc in accs {
        all.merge(acc);
    }
    all.finish()
}

/// One folder to read, for one item.
struct Task {
    item: usize,
    dir: PathBuf,
    /// The file system the item started on; folders on another one are skipped.
    dev: u64,
}

struct QueueState {
    tasks: VecDeque<Task>,
    /// Tasks queued or being read. The walk is over when this reaches zero.
    pending: usize,
}

struct Queue {
    state: Mutex<QueueState>,
    ready: Condvar,
}

impl Queue {
    /// The next folder to read, or `None` once every folder has been read.
    fn next(&self) -> Option<Task> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(t) = st.tasks.pop_front() {
                return Some(t);
            }
            if st.pending == 0 {
                return None;
            }
            st = self.ready.wait(st).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Queues the subfolders found while reading one folder and marks that folder done.
    fn finish(&self, found: Vec<Task>) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.pending = st.pending + found.len() - 1;
        let done = st.pending == 0;
        let more = !found.is_empty();
        st.tasks.extend(found);
        drop(st);
        if done || more {
            self.ready.notify_all();
        }
    }
}

/// Test hook: reading a folder with this name panics.
#[cfg(test)]
const PANIC_DIR: &str = "panic-here-yardmaster-test";

/// Reads one folder: counts its entries into `acc` and returns its subfolders.
fn walk_one(task: &Task, acc: &mut Acc) -> Vec<Task> {
    #[cfg(test)]
    assert!(
        task.dir.file_name().is_none_or(|n| n != PANIC_DIR),
        "injected walker panic"
    );
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(&task.dir) else {
        acc.per[task.item].unreadable += 1;
        return found;
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(err) => {
                if err.kind() != std::io::ErrorKind::NotFound {
                    acc.per[task.item].unreadable += 1;
                }
                continue;
            }
        };
        // `DirEntry::metadata` does not follow links on Unix; on Windows it reads the
        // link itself too.
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(err) => {
                if err.kind() != std::io::ErrorKind::NotFound {
                    acc.per[task.item].unreadable += 1;
                }
                continue;
            }
        };
        if meta.is_dir() {
            if dev_of(&meta) != task.dev {
                continue;
            }
            acc.count(task.item, &meta);
            found.push(Task {
                item: task.item,
                dir: entry.path(),
                dev: task.dev,
            });
        } else {
            acc.count(task.item, &meta);
        }
    }
    found
}

/// Counts for every item, kept by one thread and merged at the end.
struct Acc {
    per: Vec<Measure>,
    /// Files with more than one link: (item, device, inode) → (links, bytes, times seen).
    linked: HashMap<(usize, u64, u64), (u64, u64, u64)>,
}

impl Acc {
    fn new(items: usize) -> Self {
        Self {
            per: vec![Measure::default(); items],
            linked: HashMap::new(),
        }
    }

    fn count(&mut self, item: usize, meta: &Metadata) {
        let m = &mut self.per[item];
        if let Some(ms) = modified_ms(meta) {
            m.newest_ms = Some(m.newest_ms.map_or(ms, |n| n.max(ms)));
        }
        let bytes = allocated(meta);
        if meta.is_dir() {
            m.bytes += bytes;
            m.frees += bytes;
            return;
        }
        m.files += 1;
        match links(meta) {
            Some((dev, ino, n)) if n > 1 => {
                let e = self.linked.entry((item, dev, ino)).or_insert((n, bytes, 0));
                e.2 += 1;
            }
            _ => {
                m.bytes += bytes;
                m.frees += bytes;
            }
        }
    }

    fn merge(&mut self, other: Self) {
        for (mine, theirs) in self.per.iter_mut().zip(&other.per) {
            mine.add(theirs);
        }
        for (key, (n, bytes, seen)) in other.linked {
            let e = self.linked.entry(key).or_insert((n, bytes, 0));
            e.2 += seen;
        }
    }

    fn finish(mut self) -> Vec<Measure> {
        for ((item, _, _), (n, bytes, seen)) in self.linked {
            let m = &mut self.per[item];
            m.bytes += bytes;
            if seen >= n {
                m.frees += bytes;
            }
        }
        self.per
    }
}

fn modified_ms(meta: &Metadata) -> Option<u64> {
    let d = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    u64::try_from(d.as_millis()).ok()
}

#[cfg(unix)]
fn allocated(meta: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.blocks().saturating_mul(512)
}

#[cfg(not(unix))]
fn allocated(meta: &Metadata) -> u64 {
    meta.len()
}

#[cfg(unix)]
fn dev_of(meta: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.dev()
}

#[cfg(not(unix))]
fn dev_of(_meta: &Metadata) -> u64 {
    0
}

/// Device, inode, and link count of a file, where the OS reports them.
#[cfg(unix)]
#[allow(clippy::unnecessary_wraps)] // Same signature as the Windows twin, which has none.
fn links(meta: &Metadata) -> Option<(u64, u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((meta.dev(), meta.ino(), meta.nlink()))
}

#[cfg(not(unix))]
fn links(_meta: &Metadata) -> Option<(u64, u64, u64)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(path: &Path, bytes: usize) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, vec![7u8; bytes]).unwrap();
    }

    #[test]
    fn counts_nested_files_and_newest_change() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("a/b/c.bin"), 10_000);
        write(&dir.path().join("a/d.bin"), 20_000);
        write(&dir.path().join("e.bin"), 5_000);
        let m = measure(dir.path());
        assert_eq!(m.files, 3);
        assert!(m.bytes >= 35_000, "{m:?}");
        assert_eq!(m.bytes, m.frees);
        assert!(m.newest_ms.is_some());
        assert_eq!(m.unreadable, 0);
    }

    #[test]
    fn a_panicking_folder_does_not_hang_the_scan() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("ok/a.bin"), 10_000);
        write(&dir.path().join(format!("x/{PANIC_DIR}/b.bin")), 10_000);
        write(&dir.path().join("x/c.bin"), 10_000);
        let (tx, rx) = std::sync::mpsc::channel();
        let root = dir.path().to_path_buf();
        std::thread::spawn(move || {
            let _ = tx.send(measure_all(&[vec![root]], 3));
        });
        let ms = rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("the scan finished");
        assert!(
            ms[0].files >= 2,
            "the other folders still count: {:?}",
            ms[0]
        );
        assert!(ms[0].unreadable >= 1, "the lost folder is not hidden");
    }

    #[test]
    fn missing_paths_measure_zero() {
        let m = measure(Path::new("/definitely/not/here/yardmaster"));
        assert_eq!(m, Measure::default());
    }

    #[test]
    fn many_items_in_one_walk_keep_their_own_counts() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..20 {
            for j in 0..10 {
                write(
                    &dir.path().join(format!("item{i}/sub{j}/f.bin")),
                    1_000 * (i + 1),
                );
            }
        }
        let items: Vec<Vec<PathBuf>> = (0..20)
            .map(|i| vec![dir.path().join(format!("item{i}"))])
            .collect();
        let ms = measure_all(&items, 4);
        assert_eq!(ms.len(), 20);
        for (i, m) in ms.iter().enumerate() {
            assert_eq!(m.files, 10, "item {i}");
        }
        assert!(ms[19].bytes > ms[0].bytes);
    }

    #[test]
    fn several_paths_make_one_item() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("x.avd/disk.img"), 8_000);
        write(&dir.path().join("x.ini"), 100);
        let ms = measure_all(
            &[vec![dir.path().join("x.avd"), dir.path().join("x.ini")]],
            2,
        );
        assert_eq!(ms[0].files, 2);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write(&outside.path().join("big.bin"), 200_000);
        fs::create_dir_all(dir.path().join("inner")).unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("inner/link")).unwrap();
        let m = measure(dir.path());
        assert!(m.bytes < 100_000, "followed a link: {m:?}");
        assert_eq!(m.files, 1, "the link itself counts as one entry");
    }

    #[cfg(unix)]
    #[test]
    fn hard_links_count_once_and_free_only_when_all_inside() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store");
        let project = dir.path().join("project");
        write(&store.join("shared.bin"), 64_000);
        write(&store.join("own.bin"), 64_000);
        fs::create_dir_all(&project).unwrap();
        fs::hard_link(store.join("shared.bin"), project.join("shared.bin")).unwrap();
        fs::hard_link(store.join("own.bin"), store.join("own-again.bin")).unwrap();

        let m = measure(&store);
        let single = measure(&store.join("own.bin")).bytes;
        // own.bin twice inside the store: counted once, freed. shared.bin also lives in
        // the project: counted, not freed.
        assert_eq!(m.files, 3);
        assert_eq!(
            m.bytes,
            single * 2 + allocated(&fs::symlink_metadata(&store).unwrap())
        );
        assert_eq!(m.frees, m.bytes - single);

        // Measured together, every link is inside: everything frees.
        let both = measure_all(&[vec![store.clone(), project.clone()]], 2);
        assert_eq!(both[0].frees, both[0].bytes);
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_folders_are_counted_not_fatal() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("locked");
        write(&locked.join("f.bin"), 1_000);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let m = measure(dir.path());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        // Root can read anything; only check when the lock held.
        if m.unreadable > 0 {
            assert_eq!(m.files, 0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_entry_metadata_increments_unreadable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let noexec = dir.path().join("noexec");
        write(&noexec.join("f.bin"), 1_000);
        // Read-only (no execute/search bit): read_dir succeeds, entry.metadata() fails EACCES.
        fs::set_permissions(&noexec, fs::Permissions::from_mode(0o400)).unwrap();
        let stat_failed = fs::symlink_metadata(noexec.join("f.bin")).is_err();
        let m = measure(&noexec);
        fs::set_permissions(&noexec, fs::Permissions::from_mode(0o755)).unwrap();
        if stat_failed {
            assert_eq!(m.unreadable, 1, "{m:?}");
            assert_eq!(m.files, 0, "{m:?}");
        }
    }
}
