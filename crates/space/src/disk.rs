//! The volume holding the home folder.

use std::path::Path;

use crate::model::Disk;

/// The mounted volume `path` lives on (the longest mount point that contains it), with
/// its capacity and free bytes. `None` when the OS lists no such volume.
///
/// On macOS the home folder sits on the Data volume (`/System/Volumes/Data`), which
/// shares its container with `/`; it takes the name of the `/` volume (`Macintosh HD`)
/// so the user sees the name Finder shows.
#[must_use]
pub fn disk_for(path: &Path) -> Option<Disk> {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let list = disks.list();
    let best = list
        .iter()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_temp_folder_is_on_some_disk() {
        let dir = std::env::temp_dir();
        let resolved = dir.canonicalize().unwrap_or_else(|_| dir.clone());
        if let Some(d) = disk_for(&dir) {
            assert!(d.total >= d.available);
            assert!(!d.name.is_empty(), "{:?}", d.name);
            assert!(resolved.starts_with(&d.mount));
        }
    }
}
