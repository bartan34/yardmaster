//! Small filesystem helpers shared with the other crates.

use std::fs;
use std::path::{Path, PathBuf};

/// Rename a broken file Yardmaster keeps to `<name>.bad` (or `.bad.1`, `.bad.2`, …
/// when that is taken), never deleting it and never replacing an earlier `.bad`: the
/// new name is claimed with a hard link (which fails when the name exists), and only
/// then is the old name removed. Where the file system has no hard links it falls back
/// to check-then-rename. `fallback` names it when `path` has no file name.
///
/// # Errors
///
/// Returns the OS error when `path` is missing or cannot be renamed; it is then still
/// where it was.
pub fn set_aside(path: &Path, fallback: &str) -> std::io::Result<PathBuf> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
