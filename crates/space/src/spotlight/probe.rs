//! How many items Spotlight holds from a folder: `mdfind -count -onlyin <folder> -name .`
//! (every item with a dot in its name, the same query the measurements used; Spotlight
//! answers `kMDItemFSName == "*"` with 0). Read-only.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::Runner;

const MDFIND: &str = "/usr/bin/mdfind";
const TIMEOUT: Duration = Duration::from_secs(10);
/// At most this many `mdfind` run at once.
pub const PARALLEL: usize = 8;

/// Items Spotlight holds from `folder`; `None` when `mdfind` failed or timed out.
#[must_use]
pub fn count(runner: &dyn Runner, folder: &Path) -> Option<u64> {
    let args: Vec<OsString> = vec![
        "-count".into(),
        "-onlyin".into(),
        folder.as_os_str().to_owned(),
        "-name".into(),
        ".".into(),
    ];
    let out = runner.run(Path::new(MDFIND), &args, None, TIMEOUT).ok()?;
    if !out.ok() {
        return None;
    }
    out.stdout.trim().parse().ok()
}

/// [`count`] for each folder, [`PARALLEL`] at a time from one queue (a slow folder does
/// not hold up the others), in the same order.
#[must_use]
pub fn counts(runner: &dyn Runner, folders: &[PathBuf]) -> Vec<Option<u64>> {
    let next = AtomicUsize::new(0);
    let mut out = vec![None; folders.len()];
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..PARALLEL.min(folders.len()))
            .map(|_| {
                s.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(f) = folders.get(i) else { break };
                        done.push((i, count(runner, f)));
                    }
                    done
                })
            })
            .collect();
        for w in workers {
            for (i, n) in w.join().unwrap_or_default() {
                if let Some(slot) = out.get_mut(i) {
                    *slot = n;
                }
            }
        }
    });
    out
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::spotlight::run::fake::{ok, Fake};
    use crate::spotlight::Output;

    #[test]
    fn counts_in_order_and_maps_failures() {
        let fake = Fake::new(|c| {
            assert_eq!(c.program, Path::new("/usr/bin/mdfind"));
            match c.args[2].as_str() {
                "/a" => ok("12\n"),
                "/b" => ok("garbage"),
                "/c" => Ok(Output {
                    code: None,
                    stdout: String::new(),
                    timed_out: true,
                }),
                _ => ok("0"),
            }
        });
        let folders: Vec<PathBuf> = ["/a", "/b", "/c", "/d", "/e"]
            .iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(
            counts(&fake, &folders),
            vec![Some(12), None, None, Some(0), Some(0)]
        );
        let c = &fake.calls()[0];
        assert_eq!(c.args[0], "-count");
        assert_eq!(c.args[3..], ["-name".to_string(), ".".to_string()]);
    }
}
