//! Small filesystem helpers. Symlinks are never followed: a vendor directory may link
//! into shared locations (skills, plugins) whose size does not belong to it.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

/// Deepest directory level [`tree_bytes`] descends to.
const MAX_DEPTH: usize = 8;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// A temp file path next to `name` in `parent`, unique across threads and processes
/// (`{name}.{pid}.{seq}.tmp`, prefixed with `.` when `name` does not already start
/// with one so it never looks like a real config or data file).
pub(crate) fn unique_temp_path(parent: &Path, name: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let prefix = if name.starts_with('.') { "" } else { "." };
    parent.join(format!("{prefix}{name}.{}.{seq}.tmp", std::process::id()))
}

/// Rename a broken file Yardmaster keeps to `<name>.bad` (or `.bad.1`, `.bad.2`, …
/// when that is taken), never deleting it and never replacing an earlier `.bad`: the
/// new name is claimed with a hard link (which fails when the name exists), and only
/// then is the old name removed. Where the file system has no hard links it falls back
/// to check-then-rename. `fallback` names it when `path` has no file name.
pub(crate) fn set_aside(path: &Path, fallback: &str) -> std::io::Result<PathBuf> {
    let name = path
        .file_name()
        .map_or_else(|| fallback.to_owned(), |n| n.to_string_lossy().into_owned());
    for n in 0..100u32 {
        let aside = if n == 0 {
            path.with_file_name(format!("{name}.bad"))
        } else {
            path.with_file_name(format!("{name}.bad.{n}"))
        };
        match fs::hard_link(path, &aside) {
            Ok(()) => {
                fs::remove_file(path)?;
                return Ok(aside);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(e),
            Err(_) => {
                if fs::symlink_metadata(&aside).is_ok() {
                    continue;
                }
                fs::rename(path, &aside)?;
                return Ok(aside);
            }
        }
    }
    Err(std::io::Error::other("no free name to set the file aside"))
}

/// Size of a file, or of a directory tree (bounded depth). Unreadable entries count 0.
pub(crate) fn tree_bytes(path: &Path) -> u64 {
    walk_bytes(path, 0, MAX_DEPTH)
}

/// [`tree_bytes`] down to `max_depth` levels (a checkout with `node_modules` is deep).
pub(crate) fn tree_bytes_to(path: &Path, max_depth: usize) -> u64 {
    walk_bytes(path, 0, max_depth)
}

fn walk_bytes(path: &Path, depth: usize, max_depth: usize) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() || depth >= max_depth {
        return 0;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| walk_bytes(&e.path(), depth + 1, max_depth))
        .fold(0u64, u64::saturating_add)
}

/// Modification time in milliseconds since the Unix epoch.
pub(crate) fn modified_ms(path: &Path) -> Option<u64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    let ms = modified.duration_since(UNIX_EPOCH).ok()?.as_millis();
    u64::try_from(ms).ok()
}

/// Latest modification time of a file, or of a directory and everything below it
/// (bounded depth, links not followed), in milliseconds since the Unix epoch.
pub(crate) fn tree_modified_ms(path: &Path) -> Option<u64> {
    walk_modified(path, 0, MAX_DEPTH)
}

/// [`tree_modified_ms`] down to `max_depth` levels.
pub(crate) fn tree_modified_ms_to(path: &Path, max_depth: usize) -> Option<u64> {
    walk_modified(path, 0, max_depth)
}

fn walk_modified(path: &Path, depth: usize, max_depth: usize) -> Option<u64> {
    let meta = fs::symlink_metadata(path).ok()?;
    let own = meta
        .modified()
        .ok()
        .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| u64::try_from(d.as_millis()).ok());
    if !meta.is_dir() || depth >= max_depth {
        return own;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return own;
    };
    entries
        .flatten()
        .filter_map(|e| walk_modified(&e.path(), depth + 1, max_depth))
        .chain(own)
        .max()
}

/// Regular files directly inside `dir` with extension `ext`, sorted by path.
pub(crate) fn files_with_ext(dir: &Path, ext: &str) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        let is_file = entry.file_type().is_ok_and(|t| t.is_file());
        if is_file && path.extension().is_some_and(|e| e == ext) {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

/// Directories directly inside `dir` (not symlinks), sorted by path.
pub(crate) fn subdirs(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_files_and_trees() {
        let dir = std::env::temp_dir().join(format!("yardmaster-fsutil-{}", std::process::id()));
        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::write(dir.join("x.jsonl"), b"12345").unwrap();
        fs::write(dir.join("a/b/y.txt"), b"123").unwrap();
        fs::write(dir.join("z.txt"), b"1").unwrap();
        assert_eq!(tree_bytes(&dir.join("x.jsonl")), 5);
        assert_eq!(tree_bytes(&dir), 9);
        assert_eq!(tree_bytes(&dir.join("missing")), 0);
        assert_eq!(files_with_ext(&dir, "jsonl").unwrap().len(), 1);
        assert_eq!(subdirs(&dir).unwrap(), vec![dir.join("a")]);
        assert!(modified_ms(&dir.join("x.jsonl")).is_some());
        let a = unique_temp_path(&dir, "manifest.json");
        let b = unique_temp_path(&dir, "manifest.json");
        assert_ne!(a, b);
        assert!(a.file_name().unwrap().to_string_lossy().starts_with('.'));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn set_aside_takes_the_next_free_name_and_keeps_earlier_ones() {
        let dir = std::env::temp_dir().join(format!("yardmaster-aside-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ledger.json");
        fs::write(dir.join("ledger.json.bad"), b"first").unwrap();
        fs::write(&file, b"second").unwrap();
        let aside = set_aside(&file, "ledger.json").unwrap();
        assert_eq!(aside, dir.join("ledger.json.bad.1"));
        assert!(!file.exists());
        assert_eq!(fs::read(dir.join("ledger.json.bad")).unwrap(), b"first");
        assert_eq!(fs::read(&aside).unwrap(), b"second");
        assert!(set_aside(&file, "ledger.json").is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
