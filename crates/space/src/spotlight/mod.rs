//! Spotlight (macOS): which development folders Spotlight indexes, and keeping chosen
//! ones out of its index through Spotlight's own privacy list.
//!
//! The list is the one System Settings → Spotlight → Search Privacy shows. It is
//! changed only through [`apply`]: a dry run ([`apply::plan`], the only way to build a
//! [`Plan`]), then [`apply::apply`], which checks every step again, changes one entry,
//! reads the whole list back (nothing else may have gone), and records the entry in
//! [`record`] so it can be undone. Yardmaster removes only entries it recorded; the
//! user's own entries are never touched. Spotlight itself is never turned off and its
//! index is never erased or rebuilt.
//!
//! Every outside program runs through a [`Runner`], so tests use fakes: `osascript`
//! for the list ([`exclusions`]), `mdfind` for counts ([`probe`]), `ps` for Spotlight's
//! CPU and memory ([`impact`]).

pub mod apply;
pub mod candidates;
pub mod choices;
pub mod exclusions;
pub mod impact;
pub mod powerlog;
pub mod probe;
pub mod record;
pub mod report;
mod run;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use apply::{ApplyReport, Plan, Step, StepResult};
pub use exclusions::ListError;
pub use impact::{Churn, CpuSource, Impact, Sample, Window};
pub use report::{measure, preview_folder, report, restate, settle, FolderPreview};
pub use run::{Output, Runner, SystemRunner};

/// The folder group a row is listed under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// A project's build output (`target`, `.next`, `dist`, `build`, `DerivedData`).
    BuildOutput,
    /// A project's installed dependencies (`node_modules`, `.venv`, `Pods`).
    Dependencies,
    /// Editor and agent apps' data in `~/Library/Application Support`.
    EditorData,
    /// AI agents' own folders (`~/.claude`, `~/.codex`, …).
    AgentData,
    /// Package manager caches and stores.
    PackageCache,
    /// Toolchains and SDKs (Xcode support files, Android SDK, rustup, …).
    Toolchain,
    /// Local AI models.
    LocalModels,
    /// Folders the user added by hand.
    Custom,
}

/// A folder the page lists. Its id is its absolute path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    /// Absolute path, no trailing slash; also the row's id.
    pub path: PathBuf,
    /// The group it is listed under.
    pub group: Group,
    /// Short name: `portkit · target`, `Cursor`, `pnpm store`.
    pub label: String,
    /// What writes to it, when known: `cargo build`, `workspace state`.
    pub writer: Option<String>,
}

/// What Spotlight does with a folder right now, measured, never assumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Spotlight holds files from it.
    Indexed,
    /// Not on the privacy list and Spotlight holds nothing from it (hidden folders in
    /// the home folder, `.noindex` names, `~/Library/Caches`, or an empty folder).
    NotIndexed,
    /// On the privacy list because Yardmaster put it there (recorded).
    ExcludedByYardmaster,
    /// On the privacy list (itself or a folder above it), put there by the user.
    ExcludedByUser,
    /// The count failed or timed out.
    Unknown,
}

/// A change waiting for apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    /// Add the folder to the privacy list.
    Exclude,
    /// Remove Yardmaster's entry for the folder.
    Include,
}

/// One folder on the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    /// The folder.
    pub candidate: Candidate,
    /// What Spotlight does with it now.
    pub status: Status,
    /// Items Spotlight holds from it (`mdfind -count`); `None` when the count failed.
    pub indexed: Option<u64>,
    /// Chosen by the user (in the settings) to be kept out.
    pub chosen: bool,
    /// What apply would change for it, if anything.
    pub pending: Option<Change>,
    /// Files changed in it over the last 24 hours, when measured.
    pub changes_24h: Option<u64>,
}

/// Whether the privacy-list functions can be used on this Mac.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "state", content = "detail")]
pub enum Api {
    /// The list can be read and changed.
    Ready,
    /// Not macOS.
    Unsupported,
    /// The functions are missing, the list cannot be read, or this macOS version failed
    /// the self-test: the page shows System Settings' own steps instead.
    Unavailable(String),
}

/// The Spotlight page's state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpotlightReport {
    /// Whether the privacy list can be used.
    pub api: Api,
    /// The feature's main switch (settings).
    pub enabled: bool,
    /// Every listed folder, grouped by [`Group`] in the order of the enum, then by
    /// indexed count (largest first).
    pub rows: Vec<Row>,
    /// Entries on the privacy list that Yardmaster did not add and that are not a row
    /// (the user's own), shown read-only.
    pub others: Vec<PathBuf>,
    /// Entries Yardmaster recorded that are no longer on the list (removed in System
    /// Settings); they are dropped from the record on the next apply.
    pub lost: Vec<PathBuf>,
    /// What keeping every currently indexed row out would take off Spotlight's plate,
    /// for the switched-off page's button.
    pub potential: Potential,
    /// When it was measured, in ms since the Unix epoch.
    pub checked_at_ms: u64,
}

/// Sums over the rows whose status is [`Status::Indexed`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Potential {
    /// How many such rows.
    pub folders: u32,
    /// Items Spotlight holds from them.
    pub indexed: u64,
    /// Files changed in them over the last 24 hours (rows without a measurement count
    /// as 0).
    pub changes_24h: u64,
}

/// Why a folder may not be added to the privacy list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Forbidden {
    /// Not an absolute path, or with `.` / `..` parts.
    NotAbsolute,
    /// Outside the home folder.
    OutsideHome,
    /// The home folder itself or a folder above it.
    Home,
    /// Desktop, Documents, Downloads, Library, or another top folder of the home.
    TopFolder,
    /// It is, or holds, Xcode's archives: Xcode finds their debug symbols through
    /// Spotlight.
    XcodeArchives,
    /// Not an existing folder (a file, a missing path, or a link).
    NotAFolder,
}

/// Home-folder children that may never be excluded themselves (folders inside them
/// may).
const TOP_FOLDERS: &[&str] = &[
    "Desktop",
    "Documents",
    "Downloads",
    "Library",
    "Movies",
    "Music",
    "Pictures",
    "Public",
    "Applications",
    "Library/Application Support",
    "Library/Developer",
    "Library/Mobile Documents",
    "Library/CloudStorage",
    "Library/Mail",
    "Library/Messages",
];

/// Xcode's archives (debug symbols are found through Spotlight).
const XCODE_ARCHIVES: &str = "Library/Developer/Xcode/Archives";

/// Whether `path` may go on the privacy list, by its name only (no file system
/// access): `None` when it may.
#[must_use]
pub fn forbidden_name(path: &Path, home: &Path) -> Option<Forbidden> {
    let text = path.to_string_lossy();
    if !path.is_absolute() || text.split('/').any(|s| s == "." || s == "..") {
        return Some(Forbidden::NotAbsolute);
    }
    let path = Path::new(text.trim_end_matches('/'));
    if home.starts_with(path) {
        return Some(Forbidden::Home);
    }
    let Ok(rel) = path.strip_prefix(home) else {
        return Some(Forbidden::OutsideHome);
    };
    // macOS volumes are usually case-insensitive (`~/desktop` is Desktop), and
    // canonicalizing keeps the case it was given: compare without case.
    let rel = PathBuf::from(rel.to_string_lossy().to_lowercase());
    if TOP_FOLDERS
        .iter()
        .any(|t| rel == Path::new(&t.to_lowercase()))
    {
        return Some(Forbidden::TopFolder);
    }
    let archives = PathBuf::from(XCODE_ARCHIVES.to_lowercase());
    if rel.starts_with(&archives) || archives.starts_with(&rel) {
        return Some(Forbidden::XcodeArchives);
    }
    None
}

/// [`forbidden_name`], then: the path must be an existing folder, not a symbolic link,
/// and its canonical form must pass the same name check (no link above it leading out
/// of the home folder).
#[must_use]
pub fn forbidden(path: &Path, home: &Path) -> Option<Forbidden> {
    if let Some(f) = forbidden_name(path, home) {
        return Some(f);
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Some(Forbidden::NotAFolder);
    };
    if !meta.is_dir() {
        return Some(Forbidden::NotAFolder);
    }
    let Ok(real) = std::fs::canonicalize(path) else {
        return Some(Forbidden::NotAFolder);
    };
    let real_home = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    forbidden_name(&real, &real_home)
}

/// `path` without a trailing slash, as the privacy list compares entries.
#[must_use]
pub fn norm(path: &str) -> &str {
    let t = path.trim_end_matches('/');
    if t.is_empty() {
        "/"
    } else {
        t
    }
}

/// Where Yardmaster keeps the Spotlight files: `<data_dir>/spotlight`.
#[must_use]
pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("spotlight")
}

/// `<data_dir>/spotlight/last-report.json`: the last measured page, so the app shows it
/// at once after a restart (measuring takes seconds).
#[must_use]
pub fn last_report_file(data_dir: &Path) -> PathBuf {
    dir(data_dir).join("last-report.json")
}

/// Stores the last measured page (atomic, 0600).
///
/// # Errors
///
/// When the file cannot be written.
pub fn save_last_report(data_dir: &Path, report: &SpotlightReport) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(report).map_err(std::io::Error::other)?;
    record::write_private(&last_report_file(data_dir), &bytes)
}

/// The last measured page; `None` when missing or unreadable (it is only a cache).
#[must_use]
pub fn load_last_report(data_dir: &Path) -> Option<SpotlightReport> {
    let bytes = std::fs::read(last_report_file(data_dir)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    #[test]
    fn forbidden_names() {
        let home = Path::new("/Users/a");
        let ok = |p: &str| forbidden_name(Path::new(p), home);
        assert_eq!(ok("/Users/a/Desktop/portkit/target"), None);
        assert_eq!(ok("/Users/a/Library/Application Support/Cursor"), None);
        assert_eq!(ok("/Users/a/Library/Developer/Xcode/DerivedData"), None);
        assert_eq!(ok("/Users/a/.claude"), None);
        assert_eq!(ok("/Users/a"), Some(Forbidden::Home));
        assert_eq!(ok("/Users/a/"), Some(Forbidden::Home));
        assert_eq!(ok("/Users"), Some(Forbidden::Home));
        assert_eq!(ok("/"), Some(Forbidden::Home));
        assert_eq!(ok("/Applications"), Some(Forbidden::OutsideHome));
        assert_eq!(ok("/Users/b/x"), Some(Forbidden::OutsideHome));
        assert_eq!(ok("/Users/ab/x"), Some(Forbidden::OutsideHome));
        assert_eq!(ok("relative"), Some(Forbidden::NotAbsolute));
        assert_eq!(ok("/Users/a/x/../Desktop"), Some(Forbidden::NotAbsolute));
        assert_eq!(ok("/Users/a/Desktop"), Some(Forbidden::TopFolder));
        assert_eq!(ok("/Users/a/Documents/"), Some(Forbidden::TopFolder));
        assert_eq!(ok("/Users/a/Library"), Some(Forbidden::TopFolder));
        // Case-insensitive volumes: another spelling is the same folder.
        assert_eq!(ok("/Users/a/desktop"), Some(Forbidden::TopFolder));
        assert_eq!(
            ok("/Users/a/library/application support/"),
            Some(Forbidden::TopFolder)
        );
        assert_eq!(
            ok("/Users/a/library/developer/xcode/archives/x"),
            Some(Forbidden::XcodeArchives)
        );
        assert_eq!(ok("/Users/a/desktop/proj/target"), None);
        assert_eq!(
            ok("/Users/a/Library/Developer/Xcode"),
            Some(Forbidden::XcodeArchives)
        );
        assert_eq!(
            ok("/Users/a/Library/Developer/Xcode/Archives/2026-12-01"),
            Some(Forbidden::XcodeArchives)
        );
    }

    #[test]
    fn forbidden_checks_the_disk() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        std::fs::create_dir_all(home.join("p/target")).unwrap();
        std::fs::write(home.join("file"), b"x").unwrap();
        assert_eq!(forbidden(&home.join("p/target"), &home), None);
        assert_eq!(
            forbidden(&home.join("file"), &home),
            Some(Forbidden::NotAFolder)
        );
        assert_eq!(
            forbidden(&home.join("missing"), &home),
            Some(Forbidden::NotAFolder)
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(t.path(), home.join("out")).unwrap();
            assert_eq!(
                forbidden(&home.join("out"), &home),
                Some(Forbidden::NotAFolder)
            );
            std::fs::create_dir_all(t.path().join("elsewhere")).unwrap();
            std::os::unix::fs::symlink(t.path(), home.join("up")).unwrap();
            assert_eq!(
                forbidden(&home.join("up/elsewhere"), &home),
                Some(Forbidden::OutsideHome)
            );
        }
    }

    #[test]
    fn last_report_round_trip() {
        let t = tempfile::tempdir().unwrap();
        assert!(load_last_report(t.path()).is_none());
        let r = SpotlightReport {
            api: Api::Unavailable("x".into()),
            enabled: true,
            rows: vec![Row {
                candidate: Candidate {
                    path: PathBuf::from("/Users/a/p/target"),
                    group: Group::BuildOutput,
                    label: "p · target".into(),
                    writer: None,
                },
                status: Status::Indexed,
                indexed: Some(3),
                chosen: true,
                pending: Some(Change::Exclude),
                changes_24h: None,
            }],
            others: vec![PathBuf::from("/Users/a/q")],
            lost: Vec::new(),
            potential: Potential {
                folders: 1,
                indexed: 3,
                changes_24h: 0,
            },
            checked_at_ms: 7,
        };
        save_last_report(t.path(), &r).unwrap();
        assert_eq!(load_last_report(t.path()), Some(r));
        std::fs::write(last_report_file(t.path()), "{").unwrap();
        assert!(load_last_report(t.path()).is_none());
    }

    #[test]
    fn norm_trims_slashes() {
        assert_eq!(norm("/a/b/"), "/a/b");
        assert_eq!(norm("/a/b"), "/a/b");
        assert_eq!(norm("/"), "/");
    }
}
