//! The volume holding the home folder.

use std::path::{Path, PathBuf};

use crate::model::Disk;

/// The mounted volume `path` lives on (the longest mount point that contains it), with
/// its capacity and free bytes. `None` when the OS lists no such volume.
///
/// On macOS the home folder sits on the Data volume (`/System/Volumes/Data`), which
/// shares its container with `/`; it takes the name of the `/` volume (`Macintosh HD`)
/// so the user sees the name Finder shows.
#[must_use]
pub fn disk_for(path: &Path) -> Option<Disk> {
    let resolved = resolve(path);
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let list = disks.list();
    let best = list
        .iter()
        // Mount points are compared as listed: resolving each one would touch every
        // volume, and a stalled network mount would hang the scan.
        .filter(|d| resolved.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())?;
    let own_name = best.name().to_string_lossy().into_owned();
    let root_name = list
        .iter()
        .find(|d| d.mount_point() == Path::new("/"))
        .map(|d| d.name().to_string_lossy().into_owned());
    let name = if best.mount_point() == Path::new("/System/Volumes/Data") {
        root_name.unwrap_or(own_name)
    } else {
        own_name
    };
    let name = if name.is_empty() {
        best.mount_point().display().to_string()
    } else {
        name
    };
    Some(Disk {
        name,
        mount: best.mount_point().to_path_buf(),
        total: best.total_space(),
        available: best.available_space(),
    })
}

/// `path` with symlinks resolved (macOS lists `/private/var/…`, not `/var/…`), in the
/// form the mount points are listed in. On Windows the
/// `\\?\` verbatim prefix that `canonicalize` adds is removed, because `sysinfo`'s
/// mount points are ordinary (`C:\\`), and a verbatim path never matches one.
fn resolve(path: &Path) -> PathBuf {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        if let Some(text) = resolved.to_str() {
            // `\\?\UNC\server\share` is the verbatim form of `\\server\share`.
            if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
                return PathBuf::from(format!(r"\\{rest}"));
            }
            if let Some(rest) = text.strip_prefix(r"\\?\") {
                return PathBuf::from(rest);
            }
        }
    }
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_temp_folder_is_on_the_root_disk() {
        let dir = std::env::temp_dir();
        // The mount point is required: a `None` here used to pass this test vacuously.
        let d = disk_for(&dir).expect("the temp folder is on a listed disk");
        assert!(d.total >= d.available);
        assert!(!d.name.is_empty(), "{:?}", d.name);
        assert!(
            resolve(&dir).starts_with(resolve(&d.mount)),
            "{:?} is not under {:?}",
            resolve(&dir),
            d.mount
        );
    }

    #[cfg(windows)]
    #[test]
    fn verbatim_paths_still_match_a_mount() {
        let dir = std::env::temp_dir();
        let verbatim = PathBuf::from(format!(r"\\?\{}", dir.display()));
        assert!(disk_for(&verbatim).is_some(), "{verbatim:?} found no disk");
    }
}
