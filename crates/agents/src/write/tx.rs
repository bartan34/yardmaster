//! Shared plain-file read, backup, and atomic-replace transaction for direct text
//! edits ([`super::rules`], [`super::permissions`], [`super::statusline`]).
//!
//! Every direct edit follows the same sequence:
//! 1. check the target still matches `before`;
//! 2. write `after` to a unique temporary file beside the target (copying permissions)
//!    and `sync_all`;
//! 3. re-check the target still matches `before` (refusing before creating any backup
//!    so a refused write never leaves an orphan backup);
//! 4. back up `before` into `backups` and verify the backup reads back identically;
//! 5. rename the temporary file over the target and read it back to confirm.

use std::fs;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};

use super::{Applied, Outcome, Planned};
use crate::error::{Error, Result};
use crate::fsutil::unique_temp_path;

/// Read a plain file (not a link) of at most `max_bytes`. Returns `Ok(None)` when
/// the file does not exist.
pub(super) fn read_plain_opt(
    path: &Path,
    max_bytes: u64,
    symlink_advice: &str,
    make_err: fn(&Path, &str) -> Error,
) -> Result<Option<Vec<u8>>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(make_err(path, &e.to_string())),
    };
    if meta.file_type().is_symlink() {
        let to = fs::read_link(path).map_or_else(|_| "?".into(), |t| t.display().to_string());
        return Err(make_err(
            path,
            &format!("is a link to {to}; {symlink_advice}"),
        ));
    }
    if !meta.is_file() {
        return Err(make_err(path, "is not a plain file"));
    }
    if meta.len() > max_bytes {
        return Err(make_err(path, "is larger than 1 MiB"));
    }
    fs::read(path)
        .map(Some)
        .map_err(|e| make_err(path, &e.to_string()))
}

/// Read an existing plain file (not a link) of at most `max_bytes`.
pub(super) fn read_plain(
    path: &Path,
    max_bytes: u64,
    not_found: Option<&str>,
    symlink_advice: &str,
    make_err: fn(&Path, &str) -> Error,
) -> Result<Vec<u8>> {
    read_plain_opt(path, max_bytes, symlink_advice, make_err)?.ok_or_else(|| {
        let msg = not_found.map_or_else(
            || std::io::Error::from(ErrorKind::NotFound).to_string(),
            str::to_owned,
        );
        make_err(path, &msg)
    })
}

/// Replace `path` atomically with `after` when `read_current()` still matches `before`,
/// backing up `before` (when `Some`) into `backups` after the final unchanged check.
pub(super) fn replace(
    step: &Planned,
    path: &Path,
    before: Option<&[u8]>,
    after: &[u8],
    backups: &Path,
    label: &str,
    read_current: impl Fn() -> Result<Option<Vec<u8>>>,
) -> Applied {
    match read_current() {
        Ok(now) if now.as_deref() == before => {}
        Ok(_) => {
            return step.applied(
                Outcome::Refused,
                format!("{label} changed since the preview; preview again"),
            );
        }
        Err(e) => return step.applied(Outcome::Refused, e.to_string()),
    }
    let Some(dir) = path.parent() else {
        return step.applied(Outcome::Failed, "no parent folder");
    };
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let tmp = unique_temp_path(dir, &format!("{name}.yardmaster"));
    if let Err(e) = write_new(&tmp, after, path) {
        let _ = fs::remove_file(&tmp);
        return step.applied(
            Outcome::Failed,
            format!("cannot write {}: {e}", tmp.display()),
        );
    }
    let backup = match before {
        Some(bytes) => match back_up(path, bytes, backups) {
            Ok(backup) => Some(backup),
            Err(why) => {
                let _ = fs::remove_file(&tmp);
                return step.applied(
                    Outcome::Failed,
                    format!("no backup, nothing written: {why}"),
                );
            }
        },
        None => None,
    };
    // The last check is the one immediately before the rename: a vendor edit made while
    // the backup was being written and synced (or between the checks) must not be
    // overwritten. The backup this call made a moment ago is removed with it, so a
    // refused write leaves nothing of its own behind.
    if !matches!(read_current(), Ok(now) if now.as_deref() == before) {
        let _ = fs::remove_file(&tmp);
        if let Some(own) = &backup {
            let _ = fs::remove_file(own);
        }
        return step.applied(
            Outcome::Refused,
            format!("{label} changed while writing; nothing replaced"),
        );
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return step.applied(Outcome::Failed, format!("cannot replace the file: {e}"));
    }
    let saved = backup.map_or_else(
        || format!("created {name}"),
        |b| format!("backup at {}", b.display()),
    );
    match fs::read(path) {
        Ok(bytes) if bytes == after => step.applied(Outcome::Done, format!("written; {saved}")),
        Ok(_) => step.applied(
            Outcome::Failed,
            format!("the file reads back differently; {saved}"),
        ),
        Err(e) => step.applied(
            Outcome::Failed,
            format!("cannot read it back ({e}); {saved}"),
        ),
    }
}

/// Copy `bytes` (the current content of `path`) into `backups`, named by the time and
/// the path, and read the copy back. Removes any partial backup file on write error.
pub(super) fn back_up(
    path: &Path,
    bytes: &[u8],
    backups: &Path,
) -> std::result::Result<PathBuf, String> {
    fs::create_dir_all(backups).map_err(|e| format!("{}: {e}", backups.display()))?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let flat = flat_name(path);
    // Two backups of one file in the same millisecond (fast disks) take the next free
    // millisecond, so the name keeps its `<ms>-<path>` shape and its order.
    let mut ms = now;
    let (backup, mut file) = loop {
        let backup = backups.join(format!("{ms}-{flat}"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&backup)
        {
            Ok(file) => break (backup, file),
            Err(e) if e.kind() == ErrorKind::AlreadyExists && ms - now < 1000 => ms += 1,
            Err(e) => return Err(format!("{}: {e}", backup.display())),
        }
    };
    if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&backup);
        return Err(format!("{}: {e}", backup.display()));
    }
    drop(file);
    match fs::read(&backup) {
        Ok(copy) if copy == bytes => Ok(backup),
        Ok(_) => {
            let _ = fs::remove_file(&backup);
            Err(format!("{} reads back differently", backup.display()))
        }
        Err(e) => {
            let _ = fs::remove_file(&backup);
            Err(format!("{}: {e}", backup.display()))
        }
    }
}

/// The part of a backup's name that says which file it is: the path with every
/// character other than ASCII letters, digits, `.`, and `-` turned into `_`, leading
/// `_` dropped, and only the last 180 characters kept. Two paths that differ only in
/// such characters (or before the last 180) share it; a listing then shows both
/// files' backups, and a restore still goes through the dry run with its diff.
pub(super) fn flat_name(path: &Path) -> String {
    let flat: String = path
        .to_string_lossy()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let flat = flat.trim_start_matches('_');
    // Only ASCII is left, so any byte index is a character boundary.
    let keep = flat.len().saturating_sub(180);
    flat[keep..].to_owned()
}

/// Create `tmp` (it must not exist) with `bytes` and the permissions of `like`.
pub(super) fn write_new(tmp: &Path, bytes: &[u8], like: &Path) -> std::io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    match fs::metadata(like) {
        Ok(meta) => fs::set_permissions(tmp, meta.permissions()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}
