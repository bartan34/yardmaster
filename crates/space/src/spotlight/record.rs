//! What Yardmaster put on Spotlight's privacy list: `<data_dir>/spotlight/applied.json`
//! (0600, written atomically). Only entries recorded here are ever removed again; the
//! user's own entries are never touched.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const VERSION: u32 = 1;
const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// One folder Yardmaster added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The folder, absolute, no trailing slash.
    pub path: PathBuf,
    /// The entry as Spotlight stored it.
    pub stored: String,
    /// When it was added, in ms since the Unix epoch.
    pub at_ms: u64,
}

/// Every folder Yardmaster added and has not removed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applied {
    version: u32,
    /// The entries, oldest first.
    pub entries: Vec<Entry>,
}

impl Applied {
    /// Whether `path` is one of Yardmaster's entries.
    #[must_use]
    pub fn has(&self, path: &Path) -> bool {
        self.entries.iter().any(|e| e.path == path)
    }

    /// Records `path` (replacing an older entry for it).
    pub fn add(&mut self, path: &Path, stored: String, at_ms: u64) {
        self.remove(path);
        self.entries.push(Entry {
            path: path.to_path_buf(),
            stored,
            at_ms,
        });
    }

    /// Forgets `path`.
    pub fn remove(&mut self, path: &Path) {
        self.entries.retain(|e| e.path != path);
    }
}

/// `<data_dir>/spotlight/applied.json`.
#[must_use]
pub fn file(data_dir: &Path) -> PathBuf {
    super::dir(data_dir).join("applied.json")
}

/// The record at `file`; empty when there is none. A file that does not parse is
/// renamed aside (`.bad`, `.bad.1`, …), never deleted, and an empty record returned.
///
/// # Errors
///
/// When the file exists but cannot be read or renamed aside.
pub fn load(file: &Path) -> io::Result<Applied> {
    let meta = match fs::metadata(file) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Applied::default()),
        Err(e) => return Err(e),
    };
    let parsed = if meta.is_file() && meta.len() <= MAX_BYTES {
        serde_json::from_slice::<Applied>(&fs::read(file)?).ok()
    } else {
        None
    };
    if let Some(a) = parsed.filter(|a| a.version == VERSION) {
        return Ok(a);
    }
    let mut aside = file.with_extension("json.bad");
    let mut n = 1;
    while aside.exists() {
        aside = file.with_extension(format!("json.bad.{n}"));
        n += 1;
    }
    fs::rename(file, aside)?;
    Ok(Applied::default())
}

/// Writes the record atomically with mode 0600.
///
/// # Errors
///
/// When the folder or the file cannot be written.
pub fn save(file: &Path, applied: &Applied) -> io::Result<()> {
    let stored = Applied {
        version: VERSION,
        entries: applied.entries.clone(),
    };
    let text = serde_json::to_vec_pretty(&stored).map_err(io::Error::other)?;
    write_private(file, &text)
}

/// Writes `bytes` to `file` through a temporary file and a rename, mode 0600, creating
/// the folder (0700) when needed.
pub(crate) fn write_private(file: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = file
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no folder"))?;
    create_private_dir(dir)?;
    let name = file
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
    let tmp = dir.join(format!(
        ".{}.{}.tmp",
        name.to_string_lossy(),
        std::process::id()
    ));
    let written = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut f = options.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, file)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

pub(crate) fn create_private_dir(dir: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(dir)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_private_and_atomic() {
        let t = tempfile::tempdir().unwrap();
        let f = file(t.path());
        assert_eq!(load(&f).unwrap(), Applied::default());
        let mut a = Applied::default();
        a.add(Path::new("/Users/a/t"), "/Users/a/t/".into(), 5);
        a.add(Path::new("/Users/a/u"), "/Users/a/u".into(), 6);
        a.add(Path::new("/Users/a/t"), "/Users/a/t".into(), 7);
        save(&f, &a).unwrap();
        let back = load(&f).unwrap();
        assert_eq!(back.entries.len(), 2);
        assert!(back.has(Path::new("/Users/a/t")));
        assert_eq!(back.entries[1].at_ms, 7);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&f).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let mut b = back;
        b.remove(Path::new("/Users/a/t"));
        assert!(!b.has(Path::new("/Users/a/t")));
    }

    #[test]
    fn bad_file_is_set_aside_not_deleted() {
        let t = tempfile::tempdir().unwrap();
        let f = file(t.path());
        create_private_dir(f.parent().unwrap()).unwrap();
        fs::write(&f, b"{not json").unwrap();
        assert_eq!(load(&f).unwrap(), Applied::default());
        assert!(f.with_extension("json.bad").exists());
        fs::write(&f, b"[]").unwrap();
        load(&f).unwrap();
        assert!(f.with_extension("json.bad.1").exists());
    }
}
