//! In-app updates: Settings → General → Updates, and a line at the top of the popover.
//!
//! The check is one GET of `latest.json` from the newest published GitHub release (the
//! endpoint and the minisign public key are in `tauri.conf.json`, `plugins.updater`).
//! The release workflow writes that file from the signed updater bundles of the
//! three app builds; a draft or a pre-release is never "latest", so nothing reaches
//! users before the maintainer publishes it. `tauri-plugin-updater` makes the request
//! (system TLS, the system proxy, 30 s timeout), sends nothing about the user beyond
//! what any download sends (address, user agent), and verifies every download against
//! the public key, including the version it was signed for (`requireSignedVersion`),
//! before it installs anything.
//!
//! - **When:** in the background a few minutes after launch and then at most once a
//!   day while `update_check` is on (the default), and on every "Check for updates"
//!   click. Debug builds never check in the background.
//! - **Install:** only on a click. In place on macOS (the `.app` bundle), Windows (the
//!   NSIS installer, passive) and a Linux AppImage; then the app restarts. Everywhere
//!   else (a `.deb`, a translocated app, a debug build) the release page opens instead.
//! - **Notice:** a background check that finds a version it has not announced before
//!   sends one notification; the version is remembered in
//!   `data_dir()/updates/state.json` (0600, atomic) with the time of the last check,
//!   so a restart neither re-announces it nor checks again before a day has passed.

// Tauri's command macro requires `State` and `AppHandle` arguments by value.
#![allow(clippy::needless_pass_by_value)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::utils::config::BundleType;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::poller::{self, now_ms, Notice, Shared};
use crate::{lifecycle, util};

/// Emitted when a check or an install starts, makes progress, or ends.
pub const EVENT_CHANGED: &str = "updates://changed";
/// The project's releases on GitHub; a release page is `<this>/tag/v<version>`.
const RELEASES_URL: &str = "https://github.com/bartan34/yardmaster/releases";
/// The first background check after launch, once the app has settled.
const FIRST_CHECK: Duration = Duration::from_secs(3 * 60);
/// How often the background thread looks whether a check is due.
const TICK: Duration = Duration::from_secs(30 * 60);
/// Time between background checks.
const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// Longest wait for the update server's answer.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// Fewest milliseconds between two progress events while downloading.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// How this copy of the app takes an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallMode {
    /// Download, verify, install, and restart from the app.
    InApp,
    /// Open the release page; the user installs it like the first time.
    Download,
}

/// A release newer than the running one.
#[derive(Debug, Clone, Serialize)]
pub struct Available {
    /// Its version, without the `v`.
    pub version: String,
    /// When it was published (milliseconds since the Unix epoch), when `latest.json`
    /// says.
    pub date_ms: Option<u64>,
    /// Its page on GitHub, with the release notes.
    pub release_url: String,
}

/// What Settings and the popover show.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateStatus {
    /// The running version.
    pub current: &'static str,
    /// Settings → Updates → "Check automatically".
    pub auto_check: bool,
    /// How an update is installed on this copy.
    pub install: InstallMode,
    /// A check runs now.
    pub checking: bool,
    /// A download or install runs now.
    pub installing: bool,
    /// Bytes downloaded so far while installing.
    pub downloaded_bytes: u64,
    /// The download's size, when the server says.
    pub total_bytes: Option<u64>,
    /// The newer release the last successful check found.
    pub available: Option<Available>,
    /// Why the last check or install failed.
    pub error: Option<String>,
    /// When the last check ended, milliseconds since the Unix epoch.
    pub checked_ms: Option<u64>,
}

/// The check and install state, shared by the background thread and the commands.
#[derive(Default)]
pub struct Updates {
    state: Mutex<State>,
    /// The update the last check found, ready to install.
    pending: Mutex<Option<Update>>,
    /// Set while a check or an install runs, so a click and the background never overlap.
    busy: AtomicBool,
}

#[derive(Debug, Clone, Default)]
struct State {
    checking: bool,
    installing: bool,
    downloaded: u64,
    total: Option<u64>,
    available: Option<Available>,
    error: Option<String>,
    checked_ms: Option<u64>,
}

/// What survives a restart (`data_dir()/updates/state.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    /// When the last check ended.
    checked_ms: Option<u64>,
    /// The last version a notification announced.
    notified: Option<String>,
}

/// Clears `busy` when dropped, also on an early return.
struct BusyGuard<'a>(&'a AtomicBool);

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl Updates {
    fn state(&self) -> State {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn update(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner));
    }

    fn set_pending(&self, update: Option<Update>) {
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = update;
    }

    fn pending(&self) -> Option<Update> {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn claim(&self) -> Option<BusyGuard<'_>> {
        self.busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| BusyGuard(&self.busy))
    }

    /// Ask the update server once. `announce` (background checks) sends a notification
    /// for a version not announced before. Returns at once when a check or an install
    /// already runs.
    async fn check(&self, app: &AppHandle, announce: bool) {
        let Some(_busy) = self.claim() else {
            return;
        };
        self.update(|s| {
            s.checking = true;
            s.error = None;
        });
        changed(app);

        let result = match app.updater_builder().timeout(CHECK_TIMEOUT).build() {
            Ok(updater) => updater.check().await.map_err(|e| check_error(&e)),
            Err(e) => Err(e.to_string()),
        };
        let ended = now_ms();
        let mut stored = load_stored();
        stored.checked_ms = Some(ended);
        let mut notice = None;
        match result {
            Ok(Some(update)) => {
                let available = available(&update);
                if announce && stored.notified.as_deref() != Some(available.version.as_str()) {
                    stored.notified = Some(available.version.clone());
                    notice = Some(update_notice(&available.version, install_mode()));
                }
                self.set_pending(Some(update));
                self.update(|s| s.available = Some(available));
            }
            Ok(None) => {
                self.set_pending(None);
                self.update(|s| s.available = None);
            }
            // The last release found stays offered.
            Err(e) => self.update(|s| s.error = Some(e)),
        }
        save_stored(&stored);
        self.update(|s| {
            s.checking = false;
            s.checked_ms = Some(ended);
        });
        changed(app);
        if let Some(notice) = notice {
            poller::notify(app, &notice);
        }
    }

    /// Download, verify, and install the update the last check found, then restart.
    /// On Windows the installer takes over and the app exits inside this call.
    async fn install(&self, app: &AppHandle) -> Result<(), String> {
        if install_mode() != InstallMode::InApp {
            return Err(
                "This copy of Yardmaster cannot update itself; download the new version from the release page."
                    .to_owned(),
            );
        }
        let Some(_busy) = self.claim() else {
            return Err("A check or an update is already running.".to_owned());
        };
        let Some(update) = self.pending() else {
            return Err("No update is ready; check for updates first.".to_owned());
        };
        self.update(|s| {
            s.installing = true;
            s.downloaded = 0;
            s.total = None;
            s.error = None;
        });
        changed(app);

        let mut last_event = Instant::now();
        let result = update
            .download_and_install(
                |chunk, total| {
                    self.update(|s| {
                        s.downloaded = s.downloaded.saturating_add(chunk as u64);
                        s.total = total;
                    });
                    if last_event.elapsed() >= PROGRESS_EVERY {
                        last_event = Instant::now();
                        changed(app);
                    }
                },
                || {
                    lifecycle::record(&format!(
                        "update {} downloaded and verified",
                        update.version
                    ));
                },
            )
            .await;
        match result {
            Ok(()) => {
                lifecycle::record(&format!("update {} installed; restarting", update.version));
                // Not busy any more, in case the restart is slow or does not happen.
                self.update(|s| s.installing = false);
                changed(app);
                app.request_restart();
                Ok(())
            }
            Err(e) => {
                let message = install_error(&e);
                self.update(|s| {
                    s.installing = false;
                    s.error = Some(message.clone());
                });
                changed(app);
                Err(message)
            }
        }
    }
}

fn changed(app: &AppHandle) {
    if let Err(e) = app.emit(EVENT_CHANGED, ()) {
        eprintln!("yardmaster: emit {EVENT_CHANGED} failed: {e}");
    }
}

fn available(update: &Update) -> Available {
    Available {
        version: update.version.clone(),
        date_ms: update
            .date
            .and_then(|d| u64::try_from(d.unix_timestamp_nanos() / 1_000_000).ok()),
        release_url: release_url(Some(&update.version)),
    }
}

/// The page of release `version` (only digits, letters, `.`, and `-` are accepted), or
/// the newest release.
#[must_use]
pub fn release_url(version: Option<&str>) -> String {
    match version {
        Some(v)
            if !v.is_empty()
                && v.len() <= 64
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') =>
        {
            format!("{RELEASES_URL}/tag/v{v}")
        }
        _ => format!("{RELEASES_URL}/latest"),
    }
}

/// The plugin's error, said for the Settings line.
fn check_error(e: &tauri_plugin_updater::Error) -> String {
    use tauri_plugin_updater::Error;
    match e {
        Error::ReleaseNotFound => "GitHub has no published release to compare with.".to_owned(),
        Error::TargetNotFound(_) | Error::TargetsNotFound(_) => {
            "The newest release has no update for this system yet.".to_owned()
        }
        Error::Reqwest(e) if e.is_timeout() => "GitHub did not answer in time.".to_owned(),
        Error::Reqwest(e) if e.is_connect() => {
            "Could not reach GitHub; check the connection.".to_owned()
        }
        other => format!("The update check failed: {other}"),
    }
}

fn install_error(e: &tauri_plugin_updater::Error) -> String {
    use tauri_plugin_updater::Error;
    match e {
        Error::Minisign(_)
        | Error::SignatureUtf8(_)
        | Error::Base64(_)
        | Error::SignedVersionMismatch { .. }
        | Error::MissingSignedVersion => {
            "The download's signature did not match Yardmaster's key, so nothing was installed."
                .to_owned()
        }
        other => format!("The update was not installed: {other}"),
    }
}

/// The notification for a newly found version.
fn update_notice(version: &str, mode: InstallMode) -> Notice {
    Notice {
        title: format!("Yardmaster {version} is available"),
        body: match mode {
            InstallMode::InApp => "Install it from the popover or Settings → Updates.".to_owned(),
            InstallMode::Download => {
                "Download it from the release page (Settings → Updates).".to_owned()
            }
        },
    }
}

/// How this copy takes an update.
#[must_use]
pub fn install_mode() -> InstallMode {
    let exe = std::env::current_exe().ok();
    mode_for(
        cfg!(debug_assertions),
        tauri::utils::platform::bundle_type(),
        exe.as_deref(),
    )
}

/// In place only for a release build in a bundle the updater can replace: the macOS
/// `.app` (not while macOS runs it translocated from a read-only copy), the NSIS
/// installer, or an AppImage.
fn mode_for(debug: bool, bundle: Option<BundleType>, exe: Option<&Path>) -> InstallMode {
    if debug {
        return InstallMode::Download;
    }
    match bundle {
        Some(BundleType::App) => {
            let translocated =
                exe.is_some_and(|p| p.components().any(|c| c.as_os_str() == "AppTranslocation"));
            if translocated || !cfg!(target_os = "macos") {
                InstallMode::Download
            } else {
                InstallMode::InApp
            }
        }
        Some(BundleType::Nsis | BundleType::AppImage) => InstallMode::InApp,
        _ => InstallMode::Download,
    }
}

/// True when the background should check: the setting is on and the last check (a
/// failed one too) ended at least a day ago, or never.
fn due(auto_check: bool, checked_ms: Option<u64>, now_ms: u64) -> bool {
    auto_check && checked_ms.is_none_or(|t| now_ms.saturating_sub(t) >= DAY_MS)
}

fn state_path() -> Option<PathBuf> {
    yardmaster_core::config::data_dir().map(|d| d.join("updates").join("state.json"))
}

fn load_stored() -> Stored {
    state_path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_stored(stored: &Stored) {
    let Some(path) = state_path() else {
        return;
    };
    let result = serde_json::to_vec_pretty(stored)
        .map_err(std::io::Error::other)
        .and_then(|bytes| util::write_atomic_private(&path, &bytes));
    if let Err(e) = result {
        eprintln!("yardmaster: could not save the update state: {e}");
    }
}

fn status(app: &AppHandle) -> UpdateStatus {
    let auto_check = app.state::<Arc<Shared>>().config().app.update_check;
    let state = app.state::<Arc<Updates>>().state();
    UpdateStatus {
        current: env!("CARGO_PKG_VERSION"),
        auto_check,
        install: install_mode(),
        checking: state.checking,
        installing: state.installing,
        downloaded_bytes: state.downloaded,
        total_bytes: state.total,
        available: state.available,
        error: state.error,
        // Before the first check of this run, the last one of an earlier run.
        checked_ms: state.checked_ms.or_else(|| load_stored().checked_ms),
    }
}

/// Start the background check. Returns immediately; does nothing in a debug build.
pub fn spawn(app: AppHandle) {
    if cfg!(debug_assertions) {
        return;
    }
    let builder = thread::Builder::new().name("yardmaster-updates".into());
    let started = builder.spawn(move || {
        thread::sleep(FIRST_CHECK);
        loop {
            let auto_check = app.state::<Arc<Shared>>().config().app.update_check;
            let updates = Arc::clone(app.state::<Arc<Updates>>().inner());
            let last = updates
                .state()
                .checked_ms
                .or_else(|| load_stored().checked_ms);
            if due(auto_check, last, now_ms()) {
                tauri::async_runtime::block_on(updates.check(&app, true));
            }
            thread::sleep(TICK);
        }
    });
    if let Err(e) = started {
        eprintln!("yardmaster: could not start the update worker: {e}");
    }
}

/// The running version, the setting, and what the last check found.
#[tauri::command]
pub fn update_status(app: AppHandle) -> UpdateStatus {
    status(&app)
}

/// "Check for updates": ask the update server now (no notification; the answer is on
/// screen).
#[tauri::command]
pub async fn check_for_update(app: AppHandle) -> UpdateStatus {
    let updates = Arc::clone(app.state::<Arc<Updates>>().inner());
    updates.check(&app, false).await;
    status(&app)
}

/// "Install and restart": download, verify, install, and restart.
///
/// # Errors
///
/// Returns why nothing was installed (no update found, a download or signature
/// failure, or a copy that cannot update itself).
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let updates = Arc::clone(app.state::<Arc<Updates>>().inner());
    updates.install(&app).await
}

/// Open a release's page (or the newest release's) in the default browser.
///
/// # Errors
///
/// Returns the opener's error.
#[tauri::command]
pub fn open_release_page(app: AppHandle, version: Option<String>) -> Result<(), String> {
    app.opener()
        .open_url(release_url(version.as_deref()), None::<&str>)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_urls_accept_versions_only() {
        assert_eq!(
            release_url(Some("0.2.0")),
            "https://github.com/bartan34/yardmaster/releases/tag/v0.2.0"
        );
        assert_eq!(
            release_url(Some("0.2.0-rc.1")),
            "https://github.com/bartan34/yardmaster/releases/tag/v0.2.0-rc.1"
        );
        for bad in ["", "../../evil", "1.0/x", "1.0?x=1", "1 0"] {
            assert_eq!(
                release_url(Some(bad)),
                "https://github.com/bartan34/yardmaster/releases/latest",
                "{bad}"
            );
        }
        assert_eq!(
            release_url(None),
            "https://github.com/bartan34/yardmaster/releases/latest"
        );
    }

    #[test]
    fn a_check_is_due_daily_while_on() {
        let now = 10 * DAY_MS;
        assert!(due(true, None, now));
        assert!(due(true, Some(now - DAY_MS), now));
        assert!(!due(true, Some(now - DAY_MS + 1), now));
        assert!(!due(false, None, now));
        // A clock that went back never checks in a loop.
        assert!(!due(true, Some(now + 5), now));
    }

    #[test]
    fn only_replaceable_release_bundles_update_in_place() {
        let app = Path::new("/Applications/Yardmaster.app/Contents/MacOS/yardmaster-app");
        let translocated = Path::new(
            "/private/var/folders/x/AppTranslocation/1234/d/Yardmaster.app/Contents/MacOS/yardmaster-app",
        );
        let mac = if cfg!(target_os = "macos") {
            InstallMode::InApp
        } else {
            InstallMode::Download
        };
        assert_eq!(mode_for(false, Some(BundleType::App), Some(app)), mac);
        assert_eq!(
            mode_for(false, Some(BundleType::App), Some(translocated)),
            InstallMode::Download
        );
        assert_eq!(
            mode_for(false, Some(BundleType::Nsis), None),
            InstallMode::InApp
        );
        assert_eq!(
            mode_for(false, Some(BundleType::AppImage), None),
            InstallMode::InApp
        );
        for other in [BundleType::Deb, BundleType::Rpm, BundleType::Msi] {
            assert_eq!(mode_for(false, Some(other), None), InstallMode::Download);
        }
        assert_eq!(mode_for(false, None, None), InstallMode::Download);
        assert_eq!(
            mode_for(true, Some(BundleType::Nsis), None),
            InstallMode::Download
        );
    }

    #[test]
    fn the_stored_state_reads_old_and_partial_files() {
        let s: Stored = serde_json::from_str("{}").unwrap();
        assert_eq!(s, Stored::default());
        let s: Stored = serde_json::from_str(r#"{"notified":"0.2.0","extra":1}"#).unwrap();
        assert_eq!(s.notified.as_deref(), Some("0.2.0"));
        assert_eq!(s.checked_ms, None);
    }

    #[test]
    fn the_notice_names_the_version_and_where_to_install() {
        let n = update_notice("0.3.0", InstallMode::InApp);
        assert_eq!(n.title, "Yardmaster 0.3.0 is available");
        assert!(n.body.contains("Install"));
        let n = update_notice("0.3.0", InstallMode::Download);
        assert!(n.body.contains("release page"));
    }
}
