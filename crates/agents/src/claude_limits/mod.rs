//! Claude Code's plan limits from an active source, with fallback, the way CodexBar
//! does it (steipete/CodexBar, MIT; `ClaudeSourcePlanner.swift` and the fetchers it
//! plans; ideas only, no code copied). Claude Code writes its limits nowhere on disk,
//! so they are asked for:
//!
//! | Source | How | Needs |
//! |---|---|---|
//! | OAuth | `api.anthropic.com/api/oauth/usage` with Claude Code's own token | its sign-in (Keychain on macOS, `.credentials.json` elsewhere) |
//! | CLI | `claude` in a pseudo-terminal, `/usage`, the panel parsed | the `claude` binary, macOS or Linux |
//! | Web | `claude.ai/api/organizations/<id>/usage` | a `sessionKey` cookie the user pasted |
//!
//! Auto tries OAuth, then the CLI, then the web, skipping a source that cannot work
//! right now; an explicit choice runs only that source. The statusLine relay
//! (`limits relay`) is separate and always accepted. Every reading is written to the
//! same file (`limits/claude.json`, with its source), so the last one survives a
//! failure and a restart.
//!
//! Rules (CLAUDE.md, "Claude Code limits"): the token and the cookie stay in memory
//! or in the user's own files, travel only on stdin to `curl`, are never logged, and
//! are never refreshed or written back; the Keychain is read on a click unless the
//! user allows it always; a 429 holds the OAuth source for `Retry-After` or five
//! minutes; the CLI runs in the background at most every 15 minutes.

mod api;
pub(crate) use api::scope_ok;
mod cli_probe;
pub(crate) mod credentials;
pub(crate) mod desktop;
pub(crate) mod http;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use yardmaster_core::{ClaudeLimitsSource, KeychainAccess};

use crate::model::{LimitSource, RateLimits};
use crate::quota::{claude_limits_path, write_limits};
use api::ApiError;
use cli_probe::ProbeError;
use credentials::{CredentialLookup, OAuthToken};
use http::{Curl, Http};

/// How long a 429 holds the OAuth source when no `Retry-After` came.
const RATE_LIMIT_HOLD_MS: u64 = 5 * 60 * 1000;
/// The longest a `Retry-After` may hold it.
const RATE_LIMIT_MAX_MS: u64 = 60 * 60 * 1000;
/// The CLI runs in the background at most this often (a user's Refresh always runs).
pub const CLI_BACKGROUND_MS: u64 = 15 * 60 * 1000;
/// Claude Code's version for the User-Agent when it cannot be read.
const FALLBACK_VERSION: &str = "2.1.0";
/// How long the CLI probe may take.
const CLI_TIMEOUT: Duration = Duration::from_secs(25);
/// How long macOS may take to answer a Keychain read: time for the user to answer a
/// prompt after a click, none in the background.
pub(crate) const KEYCHAIN_WAIT_CLICK: Duration = Duration::from_secs(30);
pub(crate) const KEYCHAIN_WAIT_BACKGROUND: Duration = Duration::from_secs(3);

/// Where the pasted claude.ai session key is kept: `secrets/claude-session-key` under
/// Yardmaster's data directory, readable by the user only.
#[must_use]
pub fn session_key_path(data_dir: &Path) -> PathBuf {
    data_dir.join("secrets").join("claude-session-key")
}

/// The folder the CLI source runs Claude Code in.
#[must_use]
pub fn probe_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("claude-probe")
}

const SIGNED_OUT_MESSAGE: &str = "Claude Code's sign-in was cleared or signed out. Run `claude auth login` (or `claude`, then `/login`) to sign in again.";

/// Why Claude Code's sign-in needs attention from the user; shown as a calm
/// sign-in guide instead of a red error when no other source answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeSetup {
    /// A Claude Code sign-in entry exists, but its tokens were cleared (expired or signed out).
    SignedOut,
    /// No Claude Code sign-in was found on this machine.
    NoSignIn,
}

/// One ask for a reading.
#[derive(Debug, Clone)]
pub struct FetchRequest {
    /// Which source(s) to try.
    pub source: ClaudeLimitsSource,
    /// When the Keychain may be read.
    pub keychain: KeychainAccess,
    /// True when the user clicked Refresh (or changed the source): the Keychain may
    /// ask, the CLI runs whatever its last run, a 429 hold is still kept.
    pub user_action: bool,
    /// Yardmaster's data directory (`yardmaster_core::data_dir()`).
    pub data_dir: PathBuf,
    /// Claude Code's folder (`$CLAUDE_CONFIG_DIR` or `~/.claude`).
    pub claude_root: Option<PathBuf>,
    /// Claude Desktop's user data folder (`Cookies` / `Network/Cookies`), for silent fallback in `Auto`.
    pub claude_desktop_dir: Option<PathBuf>,
    /// The user's home, to find the `claude` binary.
    pub home: Option<PathBuf>,
    /// True when Yardmaster itself runs with `CLAUDE_CONFIG_DIR` set.
    pub config_dir_set: bool,
    /// Now, milliseconds since the Unix epoch.
    pub now_ms: u64,
}

/// What one source did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Attempt {
    /// The source.
    pub source: LimitSource,
    /// `None` when it gave the reading; else why not, as a sentence.
    pub error: Option<String>,
}

/// The outcome of [`ClaudeLimitsFetcher::fetch`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FetchReport {
    /// The new reading (already stored), when a source gave one.
    pub reading: Option<RateLimits>,
    /// Each source tried, in order. Empty when none could run.
    pub attempts: Vec<Attempt>,
    /// True when OAuth needs a click to read the Keychain and no other source gave a
    /// reading.
    pub needs_click: bool,
    /// Why nothing was tried, when nothing was.
    pub idle: Option<String>,
    /// Set when no source answered and Claude Code needs the user to sign in.
    pub setup: Option<ClaudeSetup>,
}

impl FetchReport {
    /// The error to show when no source gave a reading: the one failure, or each
    /// source's, named (`OAuth: … · CLI: …`).
    #[must_use]
    pub fn error(&self) -> Option<String> {
        if self.reading.is_some() {
            return None;
        }
        let failed: Vec<(LimitSource, &String)> = self
            .attempts
            .iter()
            .filter_map(|a| a.error.as_ref().map(|e| (a.source, e)))
            .collect();
        match failed.as_slice() {
            [] => self.idle.clone(),
            [(_, one)] => Some((*one).clone()),
            many => Some(
                many.iter()
                    .map(|(source, e)| format!("{}: {}", source.label(), e.trim_end_matches('.')))
                    .collect::<Vec<_>>()
                    .join(" · "),
            ),
        }
    }
}

/// The parts that reach outside: HTTP, the Keychain, and the CLI. Tests swap them.
pub(crate) trait Backends {
    fn http(&self) -> &dyn Http;
    /// The freshest Keychain credential lookup; `Err` when macOS refused. `Missing` off macOS.
    fn keychain(&self, wait: Duration, now_ms: u64) -> Result<CredentialLookup, String>;
    /// Candidate `Claude Safe Storage` Keychain passwords for Claude Desktop cookies.
    fn desktop_safe_storage(&self, wait: Duration) -> Option<Vec<Vec<u8>>>;
    /// The `/usage` screen.
    fn cli_screen(
        &self,
        claude: &Path,
        probe_dir: &Path,
        config_dir: Option<&Path>,
    ) -> Result<String, ProbeError>;
    /// The `claude` binary.
    fn find_claude(&self, home: Option<&Path>) -> Option<PathBuf>;
    /// Claude Code's version (`2.1.30`).
    fn claude_version(&self, claude: &Path) -> Option<String>;
    /// Whether the CLI source can run here (it needs `script`: macOS or Linux).
    fn cli_supported(&self) -> bool {
        cfg!(unix)
    }
}

struct System;

impl Backends for System {
    fn http(&self) -> &dyn Http {
        &Curl
    }

    #[cfg(target_os = "macos")]
    fn keychain(&self, wait: Duration, now_ms: u64) -> Result<CredentialLookup, String> {
        credentials::from_keychain(wait, now_ms)
    }

    #[cfg(not(target_os = "macos"))]
    fn keychain(&self, _wait: Duration, _now_ms: u64) -> Result<CredentialLookup, String> {
        Ok(CredentialLookup::Missing)
    }

    fn desktop_safe_storage(&self, wait: Duration) -> Option<Vec<Vec<u8>>> {
        desktop::safe_storage_passwords(wait)
    }

    fn cli_screen(
        &self,
        claude: &Path,
        probe_dir: &Path,
        config_dir: Option<&Path>,
    ) -> Result<String, ProbeError> {
        cli_probe::capture_usage(claude, probe_dir, config_dir, CLI_TIMEOUT)
    }

    fn find_claude(&self, home: Option<&Path>) -> Option<PathBuf> {
        crate::write::cli::find("claude", home?)
    }

    fn claude_version(&self, claude: &Path) -> Option<String> {
        let out = crate::write::cli::Invocation {
            program: claude.to_path_buf(),
            args: vec!["--version".to_owned()],
            env: Vec::new(),
            cwd: std::env::temp_dir(),
        }
        .run()
        .ok()?;
        version_of(&out)
    }
}

/// `2.1.30` from `2.1.30 (Claude Code)`.
fn version_of(text: &str) -> Option<String> {
    let word = text.split_whitespace().next()?;
    let ok = word.len() <= 20
        && word.contains('.')
        && word.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    ok.then(|| word.to_owned())
}

/// Keeps what must outlive one fetch: the OAuth token read after a click, a 429 hold,
/// when the CLI last ran, Claude Code's version, and the derived key for Claude Desktop's
/// fallback cookies. Lives as long as the app; nothing in it is written anywhere.
#[derive(Default)]
pub struct ClaudeLimitsFetcher {
    token: Option<OAuthToken>,
    hold_until_ms: Option<u64>,
    last_cli_ms: Option<u64>,
    version: Option<String>,
    /// The `CLAUDE_CONFIG_DIR` the CLI last read limits with (`None`: unset).
    cli_config_dir: Option<PathBuf>,
    desktop_sealing_key: Option<[u8; 16]>,
    desktop_hold_until_ms: Option<u64>,
    desktop_retry_after_ms: Option<u64>,
}

impl std::fmt::Debug for ClaudeLimitsFetcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClaudeLimitsFetcher")
            .field("token", &self.token)
            .field("hold_until_ms", &self.hold_until_ms)
            .field("last_cli_ms", &self.last_cli_ms)
            .field("version", &self.version)
            .field("cli_config_dir", &self.cli_config_dir)
            .field(
                "desktop_sealing_key",
                &self.desktop_sealing_key.map(|_| "<in memory>"),
            )
            .field("desktop_hold_until_ms", &self.desktop_hold_until_ms)
            .field("desktop_retry_after_ms", &self.desktop_retry_after_ms)
            .finish()
    }
}

impl ClaudeLimitsFetcher {
    /// A fetcher with nothing cached.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask the source(s) `request` names, store the first reading, and say what each
    /// source did.
    pub fn fetch(&mut self, request: &FetchRequest) -> FetchReport {
        self.fetch_with(&System, request)
    }

    /// Forget the cached token and fallback holds (the user switched sources or wants a fresh read).
    pub fn forget_token(&mut self) {
        self.token = None;
        self.desktop_sealing_key = None;
        self.desktop_hold_until_ms = None;
        self.desktop_retry_after_ms = None;
    }

    /// True when an OAuth token is held in memory (read after a click).
    #[must_use]
    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }

    #[allow(clippy::too_many_lines)] // orchestrates source loop, silent fallback, and setup state
    pub(crate) fn fetch_with(&mut self, env: &dyn Backends, req: &FetchRequest) -> FetchReport {
        if req.keychain == KeychainAccess::Never {
            self.desktop_sealing_key = None;
        }
        let order: &[LimitSource] = match req.source {
            ClaudeLimitsSource::Auto => &[LimitSource::Oauth, LimitSource::Cli, LimitSource::Web],
            ClaudeLimitsSource::Oauth => &[LimitSource::Oauth],
            ClaudeLimitsSource::Cli => &[LimitSource::Cli],
            ClaudeLimitsSource::Web => &[LimitSource::Web],
            ClaudeLimitsSource::Off => &[],
        };
        let auto = req.source == ClaudeLimitsSource::Auto;
        let mut report = FetchReport {
            reading: None,
            attempts: Vec::new(),
            needs_click: false,
            idle: None,
            setup: None,
        };
        let mut skipped: Vec<String> = Vec::new();
        let mut oauth_skip: Option<String> = None;
        let mut oauth_setup: Option<ClaudeSetup> = None;
        let mut cli_not_signed_in = false;
        for &source in order {
            let outcome = match source {
                LimitSource::Oauth => self.try_oauth(env, req, &mut report, &mut oauth_setup),
                LimitSource::Cli => {
                    if auto && oauth_setup == Some(ClaudeSetup::SignedOut) {
                        Step::Skip(SIGNED_OUT_MESSAGE.to_owned())
                    } else if let Some(why) = cli_unavailable(env.cli_supported()) {
                        Step::Skip(why)
                    } else {
                        self.try_cli(env, req, &mut cli_not_signed_in)
                    }
                }
                LimitSource::Web => try_web(env, req),
                LimitSource::Relay => continue,
            };
            match outcome {
                Step::Skip(why) => {
                    // In Auto a source that cannot run is passed over quietly; chosen
                    // on its own, why it cannot run is the answer.
                    if auto {
                        if source == LimitSource::Oauth {
                            oauth_skip = Some(why.clone());
                        }
                        skipped.push(why);
                    } else {
                        report.attempts.push(Attempt {
                            source,
                            error: Some(why),
                        });
                    }
                }
                Step::Failed(why) => report.attempts.push(Attempt {
                    source,
                    error: Some(why),
                }),
                Step::Read(mut limits) => {
                    limits.source = Some(source);
                    if limits.plan.is_none() {
                        limits.plan = self.token.as_ref().and_then(|t| t.plan.clone());
                    }
                    carry_over(&mut limits, crate::quota::claude_limits(&req.data_dir));
                    let path = claude_limits_path(&req.data_dir);
                    if let Err(e) = write_limits(&path, &limits) {
                        report.attempts.push(Attempt {
                            source,
                            error: Some(format!("could not store the reading ({e})")),
                        });
                        continue;
                    }
                    report.attempts.push(Attempt {
                        source,
                        error: None,
                    });
                    report.reading = Some(limits);
                    // Another source answered: nothing waits on a click or setup any more.
                    report.needs_click = false;
                    report.setup = None;
                    return report;
                }
            }
        }
        if auto {
            if let Some(limits) = self.try_desktop_fallback(env, req) {
                report.attempts.push(Attempt {
                    source: LimitSource::Web,
                    error: None,
                });
                report.reading = Some(limits);
                report.needs_click = false;
                report.setup = None;
                return report;
            }
        }
        if !report.needs_click {
            if auto {
                if oauth_setup == Some(ClaudeSetup::SignedOut) && report.attempts.is_empty() {
                    report.setup = Some(ClaudeSetup::SignedOut);
                } else if oauth_setup == Some(ClaudeSetup::NoSignIn)
                    && (report.attempts.is_empty()
                        || (report.attempts.len() == 1 && cli_not_signed_in))
                {
                    report.attempts.clear();
                    report.setup = Some(ClaudeSetup::NoSignIn);
                }
            } else if req.source == ClaudeLimitsSource::Oauth && oauth_setup.is_some() {
                report.setup = oauth_setup;
                if let Some(reason) = report.attempts.first().and_then(|a| a.error.clone()) {
                    report.idle = Some(reason);
                }
                report.attempts.clear();
            }
        }
        // Something failed after OAuth was passed over: the reason OAuth could not run
        // (usually "run `claude`, then /login") is the useful one, so it leads.
        if let Some(why) = oauth_skip.filter(|_| !report.attempts.is_empty() && !report.needs_click)
        {
            report.attempts.insert(
                0,
                Attempt {
                    source: LimitSource::Oauth,
                    error: Some(why),
                },
            );
        }
        if report.attempts.is_empty() && report.idle.is_none() {
            report.idle = Some(match req.source {
                ClaudeLimitsSource::Off => "Only the status line hands over limits.".to_owned(),
                _ => skipped
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "No source could run.".to_owned()),
            });
        }
        report
    }

    /// Silent Claude Desktop `Cookies` fallback in `Auto`. Never appends errors or
    /// sets `needs_click`; any error or cooldown returns `None` quietly.
    fn try_desktop_fallback(
        &mut self,
        env: &dyn Backends,
        req: &FetchRequest,
    ) -> Option<RateLimits> {
        if self.desktop_hold_until_ms.is_some_and(|u| u > req.now_ms) {
            return None;
        }
        if !req.user_action && self.desktop_retry_after_ms.is_some_and(|u| u > req.now_ms) {
            return None;
        }
        let desktop_dir = req.claude_desktop_dir.as_deref()?;
        let keychain_allowed = Self::keychain_allowed(req);
        let wait = if req.user_action {
            KEYCHAIN_WAIT_CLICK
        } else {
            KEYCHAIN_WAIT_BACKGROUND
        };
        let session_key = desktop::extract_session_key(
            desktop_dir,
            req.now_ms,
            &mut self.desktop_sealing_key,
            || {
                keychain_allowed
                    .then(|| env.desktop_safe_storage(wait))
                    .flatten()
            },
        )?;
        match api::web_usage(env.http(), &session_key, req.now_ms) {
            Ok(mut limits) => {
                self.desktop_hold_until_ms = None;
                self.desktop_retry_after_ms = None;
                limits.source = Some(LimitSource::Web);
                carry_over(&mut limits, crate::quota::claude_limits(&req.data_dir));
                let path = claude_limits_path(&req.data_dir);
                write_limits(&path, &limits).ok()?;
                Some(limits)
            }
            Err(ApiError::RateLimited(after)) => {
                let hold = after
                    .map_or(RATE_LIMIT_HOLD_MS, |s| s.saturating_mul(1000))
                    .clamp(60_000, RATE_LIMIT_MAX_MS);
                self.desktop_hold_until_ms = Some(req.now_ms + hold);
                None
            }
            Err(ApiError::Refused(_) | ApiError::Other(_)) => {
                self.desktop_retry_after_ms = Some(req.now_ms + CLI_BACKGROUND_MS);
                None
            }
        }
    }

    fn try_oauth(
        &mut self,
        env: &dyn Backends,
        req: &FetchRequest,
        report: &mut FetchReport,
        oauth_setup: &mut Option<ClaudeSetup>,
    ) -> Step {
        if let Some(until) = self.hold_until_ms.filter(|u| *u > req.now_ms) {
            let minutes = (until - req.now_ms).div_ceil(60_000);
            return Step::Failed(format!(
                "Anthropic asked to slow down; OAuth waits {minutes} more min."
            ));
        }
        let token = match self.token(env, req) {
            Ok(CredentialLookup::Token(t)) => t,
            Ok(CredentialLookup::SignedOut) => {
                *oauth_setup = Some(ClaudeSetup::SignedOut);
                return Step::Skip(SIGNED_OUT_MESSAGE.to_owned());
            }
            Ok(CredentialLookup::Missing) if Self::keychain_gated(req) => {
                report.needs_click = true;
                return Step::Skip(
                    "Click Refresh to let Yardmaster read Claude Code's sign-in from the Keychain."
                        .to_owned(),
                );
            }
            Ok(CredentialLookup::Missing) => {
                *oauth_setup = Some(ClaudeSetup::NoSignIn);
                return Step::Skip(
                    "Claude Code holds no Claude sign-in (it may be signed out). Run `claude`, then `/login` with your Claude account. A custom CLAUDE_CONFIG_DIR set in your shell is not visible to this app; set the folder in Settings > Limits."
                        .to_owned(),
                );
            }
            Err(e) => return Step::Failed(e),
        };
        if token.expired(req.now_ms) {
            self.token = None;
            return Step::Failed(
                "Claude Code's sign-in has expired. Run `claude` once in a terminal to renew it."
                    .to_owned(),
            );
        }
        if token.lacks_profile_scope() {
            return Step::Failed(
                "Claude Code's sign-in cannot read usage (no user:profile scope). Run `claude` and sign in again."
                    .to_owned(),
            );
        }
        let version = self.version(env, req);
        match api::oauth_usage(env.http(), &token.access, &version, req.now_ms) {
            Ok(limits) => {
                self.hold_until_ms = None;
                Step::Read(limits)
            }
            Err(ApiError::Refused(why)) => {
                self.token = None;
                Step::Failed(why)
            }
            Err(ApiError::RateLimited(after)) => {
                let hold = after
                    .map_or(RATE_LIMIT_HOLD_MS, |s| s.saturating_mul(1000))
                    .clamp(60_000, RATE_LIMIT_MAX_MS);
                self.hold_until_ms = Some(req.now_ms + hold);
                Step::Failed(format!(
                    "Anthropic asked to slow down; OAuth waits {} min.",
                    hold.div_ceil(60_000)
                ))
            }
            Err(ApiError::Other(why)) => Step::Failed(why),
        }
    }

    /// The token to use: the cached one, else the credentials file, else the Keychain
    /// when the policy allows it now.
    fn token(
        &mut self,
        env: &dyn Backends,
        req: &FetchRequest,
    ) -> Result<CredentialLookup, String> {
        if let Some(t) = self.token.as_ref().filter(|t| !t.expired(req.now_ms)) {
            return Ok(CredentialLookup::Token(t.clone()));
        }
        let mut file_signed_out = false;
        if let Some(root) = req.claude_root.as_deref() {
            match credentials::from_file_lookup(root) {
                CredentialLookup::Token(t) if !t.expired(req.now_ms) => {
                    self.token = Some(t.clone());
                    return Ok(CredentialLookup::Token(t));
                }
                CredentialLookup::SignedOut => file_signed_out = true,
                CredentialLookup::Token(_) | CredentialLookup::Missing => {}
            }
        }
        if Self::keychain_allowed(req) {
            let wait = if req.user_action {
                KEYCHAIN_WAIT_CLICK
            } else {
                KEYCHAIN_WAIT_BACKGROUND
            };
            match env.keychain(wait, req.now_ms)? {
                CredentialLookup::Token(t) => {
                    self.token = Some(t.clone());
                    return Ok(CredentialLookup::Token(t));
                }
                CredentialLookup::SignedOut => return Ok(CredentialLookup::SignedOut),
                CredentialLookup::Missing => {}
            }
        }
        Ok(if file_signed_out {
            CredentialLookup::SignedOut
        } else {
            CredentialLookup::Missing
        })
    }

    fn keychain_allowed(req: &FetchRequest) -> bool {
        match req.keychain {
            KeychainAccess::Never => false,
            KeychainAccess::OnClick => req.user_action,
            KeychainAccess::Always => true,
        }
    }

    /// True when only the Keychain policy kept OAuth from a token (macOS, on-click,
    /// in the background).
    fn keychain_gated(req: &FetchRequest) -> bool {
        cfg!(target_os = "macos") && req.keychain == KeychainAccess::OnClick && !req.user_action
    }

    fn version(&mut self, env: &dyn Backends, req: &FetchRequest) -> String {
        if self.version.is_none() {
            self.version = env
                .find_claude(req.home.as_deref())
                .and_then(|c| env.claude_version(&c));
        }
        self.version
            .clone()
            .unwrap_or_else(|| FALLBACK_VERSION.to_owned())
    }

    fn try_cli(
        &mut self,
        env: &dyn Backends,
        req: &FetchRequest,
        not_signed_in: &mut bool,
    ) -> Step {
        let Some(claude) = env.find_claude(req.home.as_deref()) else {
            return Step::Skip("The `claude` command was not found.".to_owned());
        };
        if !req.user_action
            && self
                .last_cli_ms
                .is_some_and(|at| req.now_ms.saturating_sub(at) < CLI_BACKGROUND_MS)
        {
            return Step::Skip(
                "The CLI runs at most every 15 minutes in the background.".to_owned(),
            );
        }
        self.last_cli_ms = Some(req.now_ms);
        let mut profiles = cli_profiles(req.claude_root.as_deref(), req.config_dir_set);
        if let Some(known) = &self.cli_config_dir {
            if let Some(at) = profiles
                .iter()
                .position(|p| p.as_deref() == Some(known.as_path()))
            {
                let first = profiles.remove(at);
                profiles.insert(0, first);
            }
        }
        let mut last = ProbeError::Other("No Claude Code sign-in to read.".to_owned());
        for profile in profiles {
            let read = env
                .cli_screen(&claude, &probe_dir(&req.data_dir), profile.as_deref())
                .and_then(|screen| cli_probe::parse_screen(&screen, req.now_ms));
            match read {
                Ok(limits) => {
                    self.cli_config_dir = profile;
                    return Step::Read(limits);
                }
                // Another sign-in on this Mac may be the one with a plan.
                Err(ProbeError::ApiBilling) => last = ProbeError::ApiBilling,
                Err(ProbeError::NotSignedIn(m)) => {
                    *not_signed_in = true;
                    return Step::Failed(m);
                }
                Err(e) => return Step::Failed(e.message()),
            }
        }
        Step::Failed(last.message())
    }
}

/// Why the CLI source cannot run on this platform (`unix`: macOS or Linux), if it cannot.
/// It needs the `script` pseudo-terminal tool, which Windows lacks.
fn cli_unavailable(unix: bool) -> Option<String> {
    (!unix).then(|| "The CLI source needs macOS or Linux; pick OAuth or Web.".to_owned())
}

/// The sign-ins the CLI can try: Claude Code as it starts by default, then, when its
/// folder holds a state file of its own (`<root>/.claude.json`, written when
/// `CLAUDE_CONFIG_DIR` points there, as a shell alias may), the same folder named
/// explicitly. Not when the app itself already runs with `CLAUDE_CONFIG_DIR`.
fn cli_profiles(claude_root: Option<&Path>, config_dir_set: bool) -> Vec<Option<PathBuf>> {
    let mut out = vec![None];
    if let Some(root) = claude_root.filter(|r| !config_dir_set && r.join(".claude.json").is_file())
    {
        out.push(Some(root.to_path_buf()));
    }
    out
}

fn try_web(env: &dyn Backends, req: &FetchRequest) -> Step {
    let Some(key) = read_session_key(&req.data_dir) else {
        return Step::Skip("No claude.ai session key is saved. Paste one in Settings.".to_owned());
    };
    match api::web_usage(env.http(), &key, req.now_ms) {
        Ok(limits) => Step::Read(limits),
        Err(ApiError::Refused(why) | ApiError::Other(why)) => Step::Failed(why),
        Err(ApiError::RateLimited(_)) => {
            Step::Failed("claude.ai asked to slow down. Try again in a few minutes.".to_owned())
        }
    }
}

/// How long the free resets an earlier reading counted are shown by a source that
/// cannot count them (the CLI).
const RESETS_CARRY_MS: u64 = 24 * 60 * 60 * 1000;

/// What the CLI's screen leaves out (the plan, the free resets), kept from the
/// previous reading: the plan always, the resets for a day at most.
fn carry_over(limits: &mut RateLimits, previous: Option<RateLimits>) {
    let Some(previous) = previous else {
        return;
    };
    if limits.plan.is_none() {
        limits.plan = previous.plan;
    }
    if limits.resets.is_none()
        && limits.source == Some(LimitSource::Cli)
        && limits.at_ms.saturating_sub(previous.at_ms) < RESETS_CARRY_MS
    {
        limits.resets = previous.resets;
    }
}

enum Step {
    Skip(String),
    Failed(String),
    Read(RateLimits),
}

/// A claude.ai session key as the user may paste it: the bare value, or a whole
/// `Cookie:` header with `sessionKey=…` in it. Only letters, digits, `-` and `_`.
fn clean_session_key(input: &str) -> Option<String> {
    let input = input.trim();
    let input = input
        .strip_prefix("Cookie:")
        .or_else(|| input.strip_prefix("cookie:"))
        .unwrap_or(input);
    let value = input
        .split(';')
        .map(str::trim)
        .find_map(|pair| pair.strip_prefix("sessionKey="))
        .unwrap_or(input)
        .trim();
    let ok = (20..=1024).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    ok.then(|| value.to_owned())
}

/// Save a pasted claude.ai session key (or remove it with `None`). The file is
/// readable by the user only and is written atomically.
///
/// # Errors
///
/// [`crate::Error::Io`] when the file cannot be written or removed, and
/// [`crate::Error::Invalid`] when the text holds no session key.
pub fn save_session_key(data_dir: &Path, input: Option<&str>) -> crate::Result<()> {
    let path = session_key_path(data_dir);
    let io = |source| crate::Error::Io {
        path: path.clone(),
        source,
    };
    let Some(input) = input else {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(e)),
            _ => Ok(()),
        };
    };
    let key = clean_session_key(input).ok_or_else(|| {
        crate::Error::Invalid("That is not a claude.ai session key (sessionKey=…).".to_owned())
    })?;
    let dir = path
        .parent()
        .ok_or_else(|| io(std::io::Error::other("no folder")))?;
    private_dir(dir).map_err(io)?;
    let tmp = dir.join(crate::fsutil::unique_tmp_name(
        &dir.join("claude-session-key"),
    ));
    write_private(&tmp, key.as_bytes()).map_err(io)?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io(e)
    })
}

/// Write `bytes` to a new file at `path` readable by this user only. A file (or a
/// symlink) left at `path` is removed first and the new one is created exclusively,
/// so the write never reuses another file's permissions or follows a link.
#[cfg(unix)]
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(bytes)
}

/// Create `dir` (and parents) and, on Unix, make it readable by this user only, so
/// the names of the secret files inside are not listed to other users.
pub(crate) fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(not(unix))]
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // The data directory is under the user's own profile (LOCALAPPDATA).
    std::fs::write(path, bytes)
}

/// True when a session key is saved (it is not read).
#[must_use]
pub fn has_session_key(data_dir: &Path) -> bool {
    session_key_path(data_dir).is_file()
}

fn read_session_key(data_dir: &Path) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(session_key_path(data_dir)).ok()?;
    let mut text = String::new();
    file.take(2048).read_to_string(&mut text).ok()?;
    clean_session_key(&text)
}

/// True when the `claude` command is installed where Yardmaster looks for it.
#[must_use]
pub fn claude_command_found(home: &Path) -> bool {
    crate::write::cli::find("claude", home).is_some()
}

/// True when OAuth could find a sign-in without asking: a credentials file.
#[must_use]
pub fn has_credentials_file(claude_root: &Path) -> bool {
    credentials::file_exists(claude_root)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::http::{Request, Response};
    use super::*;

    const USAGE: &str = r#"{"five_hour":{"utilization":20,"resets_at":"2026-11-09T15:00:00Z"},"seven_day":{"utilization":50,"resets_at":null}}"#;
    const TOKEN_JSON: &str = r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-FAKEFAKEFAKEFAKE","expiresAt":99999999999999,"scopes":["user:profile"],"subscriptionType":"pro"}}"#;

    struct Fake {
        http: FakeHttp,
        keychain: CredentialLookup,
        keychain_reads: RefCell<u32>,
        desktop_passwords: Option<Vec<Vec<u8>>>,
        desktop_keychain_reads: RefCell<u32>,
        screen: Option<Result<String, ProbeError>>,
        cli_runs: RefCell<u32>,
        claude: bool,
        /// The default profile is signed in to API billing; only a config dir works.
        billing_default: bool,
        cli_dirs: RefCell<Vec<Option<PathBuf>>>,
    }

    impl Default for Fake {
        fn default() -> Self {
            Self {
                http: FakeHttp::default(),
                keychain: CredentialLookup::Missing,
                keychain_reads: RefCell::new(0),
                desktop_passwords: None,
                desktop_keychain_reads: RefCell::new(0),
                screen: None,
                cli_runs: RefCell::new(0),
                claude: false,
                billing_default: false,
                cli_dirs: RefCell::new(Vec::new()),
            }
        }
    }

    #[derive(Default)]
    struct FakeHttp {
        answers: RefCell<Vec<Response>>,
        urls: RefCell<Vec<String>>,
    }

    impl Http for FakeHttp {
        fn get(&self, request: &Request<'_>) -> Result<Response, String> {
            self.urls.borrow_mut().push(request.url.to_owned());
            let mut answers = self.answers.borrow_mut();
            if answers.is_empty() {
                return Err("offline".to_owned());
            }
            Ok(answers.remove(0))
        }
    }

    impl Backends for Fake {
        fn http(&self) -> &dyn Http {
            &self.http
        }
        // The fake `claude` answers on every OS, Windows included.
        fn cli_supported(&self) -> bool {
            true
        }
        fn keychain(&self, _wait: Duration, _now: u64) -> Result<CredentialLookup, String> {
            *self.keychain_reads.borrow_mut() += 1;
            Ok(self.keychain.clone())
        }
        fn desktop_safe_storage(&self, _wait: Duration) -> Option<Vec<Vec<u8>>> {
            *self.desktop_keychain_reads.borrow_mut() += 1;
            self.desktop_passwords.clone()
        }
        fn cli_screen(
            &self,
            _c: &Path,
            _p: &Path,
            config_dir: Option<&Path>,
        ) -> Result<String, ProbeError> {
            *self.cli_runs.borrow_mut() += 1;
            self.cli_dirs
                .borrow_mut()
                .push(config_dir.map(Path::to_path_buf));
            if self.billing_default && config_dir.is_none() {
                return Err(ProbeError::ApiBilling);
            }
            self.screen
                .clone()
                .unwrap_or_else(|| Err(ProbeError::Other("no cli".to_owned())))
        }
        fn find_claude(&self, _home: Option<&Path>) -> Option<PathBuf> {
            self.claude.then(|| PathBuf::from("/fake/claude"))
        }
        fn claude_version(&self, _c: &Path) -> Option<String> {
            Some("2.1.99".to_owned())
        }
    }

    fn answer(status: u16, body: &str) -> Response {
        Response {
            status,
            retry_after_secs: None,
            cf_mitigated: false,
            body: body.as_bytes().to_vec(),
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ym-cl-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn request(dir: &Path, source: ClaudeLimitsSource, click: bool) -> FetchRequest {
        FetchRequest {
            source,
            keychain: KeychainAccess::OnClick,
            user_action: click,
            data_dir: dir.join("data"),
            claude_root: Some(dir.join("claude")),
            claude_desktop_dir: None,
            home: Some(dir.to_path_buf()),
            config_dir_set: false,
            now_ms: 1_000_000,
        }
    }

    #[test]
    fn an_api_billing_default_profile_retries_with_the_claude_folder() {
        let dir = temp("billing");
        let root = dir.join("claude");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(".claude.json"), "{}").unwrap();
        let fake = Fake {
            claude: true,
            billing_default: true,
            screen: Some(Ok("Current session\n 9% used\n".to_owned())),
            ..Fake::default()
        };
        let mut f = ClaudeLimitsFetcher::new();
        let report = f.fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Cli, true));
        assert!(report.reading.is_some());
        assert_eq!(*fake.cli_dirs.borrow(), vec![None, Some(root.clone())]);
        // The profile that worked is tried first next time.
        let report = f.fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Cli, true));
        assert!(report.reading.is_some());
        assert_eq!(fake.cli_dirs.borrow().len(), 3);
        assert_eq!(fake.cli_dirs.borrow()[2], Some(root.clone()));
        // With CLAUDE_CONFIG_DIR already set there is nothing else to try.
        let mut f = ClaudeLimitsFetcher::new();
        let mut req = request(&dir, ClaudeLimitsSource::Cli, true);
        req.config_dir_set = true;
        let report = f.fetch_with(&fake, &req);
        assert!(report.reading.is_none());
        assert!(report.error().unwrap().contains("API"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn keychain_token() -> OAuthToken {
        credentials::parse(TOKEN_JSON.as_bytes()).unwrap()
    }

    #[test]
    fn auto_uses_oauth_from_a_credentials_file_and_stores_the_reading() {
        let dir = temp("file");
        std::fs::create_dir_all(dir.join("claude")).unwrap();
        std::fs::write(dir.join("claude/.credentials.json"), TOKEN_JSON).unwrap();
        let fake = Fake::default();
        fake.http.answers.borrow_mut().push(answer(200, USAGE));
        let mut f = ClaudeLimitsFetcher::new();
        let report = f.fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Auto, false));
        let reading = report.reading.clone().unwrap();
        assert_eq!(reading.source, Some(LimitSource::Oauth));
        assert_eq!(reading.plan.as_deref(), Some("Pro"));
        assert_eq!(report.error(), None);
        assert_eq!(*fake.keychain_reads.borrow(), 0);
        let stored = crate::quota::claude_limits(&dir.join("data")).unwrap();
        assert_eq!(stored.source, Some(LimitSource::Oauth));
        assert_eq!(stored.plan.as_deref(), Some("Pro"));
        assert_eq!(stored.windows.len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_keychain_is_read_only_after_a_click_then_the_token_is_kept() {
        let dir = temp("keychain");
        let fake = Fake {
            keychain: CredentialLookup::Token(keychain_token()),
            ..Fake::default()
        };
        let mut f = ClaudeLimitsFetcher::new();
        let report = f.fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Oauth, false));
        assert_eq!(*fake.keychain_reads.borrow(), 0);
        assert!(report.reading.is_none());
        if cfg!(target_os = "macos") {
            assert!(report.needs_click);
            assert!(report.error().unwrap().contains("Click Refresh"));
        }
        fake.http.answers.borrow_mut().push(answer(200, USAGE));
        let report = f.fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Oauth, true));
        assert!(report.reading.is_some());
        assert_eq!(*fake.keychain_reads.borrow(), 1);
        // Background reads now use the cached token, without the Keychain.
        fake.http.answers.borrow_mut().push(answer(200, USAGE));
        let report = f.fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Oauth, false));
        assert!(report.reading.is_some());
        assert_eq!(*fake.keychain_reads.borrow(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_cli_reading_keeps_the_plan_and_recent_resets() {
        let resets = crate::model::ResetCredits {
            available: 2,
            next_expiry_ms: None,
            expiring: 0,
        };
        let previous = RateLimits {
            at_ms: 1_000,
            plan: Some("Max".to_owned()),
            windows: Vec::new(),
            source: Some(LimitSource::Oauth),
            resets: Some(resets.clone()),
        };
        let mut cli = RateLimits {
            at_ms: 2_000,
            plan: None,
            windows: Vec::new(),
            source: Some(LimitSource::Cli),
            resets: None,
        };
        carry_over(&mut cli, Some(previous.clone()));
        assert_eq!(cli.plan.as_deref(), Some("Max"));
        assert_eq!(cli.resets, Some(resets));
        // A day later the count is too old to repeat; an OAuth reading says its own.
        let mut late = RateLimits {
            at_ms: 1_000 + RESETS_CARRY_MS,
            resets: None,
            ..cli.clone()
        };
        carry_over(&mut late, Some(previous.clone()));
        assert_eq!(late.resets, None);
        let mut oauth = RateLimits {
            source: Some(LimitSource::Oauth),
            resets: None,
            ..cli
        };
        carry_over(&mut oauth, Some(previous));
        assert_eq!(oauth.resets, None);
    }

    #[test]
    fn a_cli_reading_in_the_background_needs_no_click() {
        let dir = temp("gated-cli");
        let fake = Fake {
            keychain: CredentialLookup::Token(keychain_token()),
            claude: true,
            screen: Some(Ok("Current session\n 9% used\nResets 3pm\n".to_owned())),
            ..Fake::default()
        };
        let mut f = ClaudeLimitsFetcher::new();
        let report = f.fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Auto, false));
        assert_eq!(*fake.keychain_reads.borrow(), 0);
        assert_eq!(report.reading.unwrap().source, Some(LimitSource::Cli));
        assert!(!report.needs_click);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_429_holds_oauth_and_auto_falls_back_to_the_cli() {
        let dir = temp("hold");
        let fake = Fake {
            keychain: CredentialLookup::Token(keychain_token()),
            claude: true,
            screen: Some(Ok("Current session\n 9% used\nResets 3pm\n".to_owned())),
            ..Fake::default()
        };
        fake.http.answers.borrow_mut().push(Response {
            status: 429,
            retry_after_secs: Some(120),
            cf_mitigated: false,
            body: Vec::new(),
        });
        let mut f = ClaudeLimitsFetcher::new();
        let report = f.fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Auto, true));
        assert_eq!(report.attempts.len(), 2);
        assert!(report.attempts[0]
            .error
            .as_deref()
            .unwrap()
            .contains("2 min"));
        assert_eq!(report.attempts[1].error, None);
        assert_eq!(report.reading.unwrap().source, Some(LimitSource::Cli));
        // Held: no request goes out within the two minutes.
        let report = f.fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Oauth, true));
        assert!(report.error().unwrap().contains("waits 2 more min"));
        assert_eq!(fake.http.urls.borrow().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_cli_runs_at_most_every_15_minutes_in_the_background() {
        let dir = temp("cli");
        let fake = Fake {
            claude: true,
            screen: Some(Ok("Current session\n 9% used\n".to_owned())),
            ..Fake::default()
        };
        let mut f = ClaudeLimitsFetcher::new();
        let mut req = request(&dir, ClaudeLimitsSource::Cli, false);
        assert!(f.fetch_with(&fake, &req).reading.is_some());
        req.now_ms += 60_000;
        let report = f.fetch_with(&fake, &req);
        assert!(report.reading.is_none());
        assert!(report.error().unwrap().contains("15 minutes"));
        req.user_action = true;
        assert!(f.fetch_with(&fake, &req).reading.is_some());
        assert_eq!(*fake.cli_runs.borrow(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn web_needs_a_saved_key_and_auto_reports_the_last_failure() {
        let dir = temp("web");
        let fake = Fake::default();
        let mut f = ClaudeLimitsFetcher::new();
        let report = f.fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Web, true));
        assert!(report.error().unwrap().contains("Paste one"));
        save_session_key(
            &dir.join("data"),
            Some("Cookie: a=b; sessionKey=sk-ant-sid01-ABCDEFGHIJKLMNOP; c=d"),
        )
        .unwrap();
        assert!(has_session_key(&dir.join("data")));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(session_key_path(&dir.join("data")))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fake.http.answers.borrow_mut().push(answer(401, ""));
        let report = f.fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Auto, true));
        // OAuth found no sign-in (skipped), the CLI is missing (skipped), the web failed:
        // the error names the web failure and the OAuth reason.
        assert_eq!(report.attempts.len(), 2);
        assert_eq!(report.attempts[0].source, LimitSource::Oauth);
        assert_eq!(report.attempts[1].source, LimitSource::Web);
        let err = report.error().unwrap();
        assert!(err.contains("refused the session key"), "{err}");
        assert!(err.contains("/login"), "{err}");
        save_session_key(&dir.join("data"), None).unwrap();
        assert!(!has_session_key(&dir.join("data")));
        assert!(save_session_key(&dir.join("data"), Some("not a key!")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cli_is_unavailable_only_off_unix() {
        assert!(cli_unavailable(true).is_none());
        assert!(cli_unavailable(false).unwrap().contains("macOS or Linux"));
    }

    #[test]
    fn off_runs_nothing() {
        let dir = temp("off");
        let fake = Fake::default();
        let report = ClaudeLimitsFetcher::new()
            .fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Off, true));
        assert!(report.attempts.is_empty(), "{:?}", report.attempts);
        assert!(report.error().unwrap().contains("status line"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn session_keys_are_cleaned() {
        assert_eq!(
            clean_session_key(" sk-ant-sid01-abcdefghijklmnop_-XYZ ").as_deref(),
            Some("sk-ant-sid01-abcdefghijklmnop_-XYZ")
        );
        assert_eq!(clean_session_key("sessionKey=short"), None);
        assert_eq!(clean_session_key("sk-ant-sid01-abc\"defghijklmnopq"), None);
        assert_eq!(
            version_of("2.1.30 (Claude Code)").as_deref(),
            Some("2.1.30")
        );
        assert_eq!(version_of("garbage"), None);
    }

    fn write_desktop_cookies_db(desktop_dir: &Path, session_key: &str, password: &[u8]) {
        use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
        use rusqlite::Connection;
        let key = desktop::derive_key(password);
        let mut payload = vec![0xAA; 32];
        payload.extend_from_slice(session_key.as_bytes());
        let len = payload.len();
        payload.resize(len + 16, 0);
        let ct = cbc::Encryptor::<aes::Aes128>::new((&key).into(), &([b' '; 16]).into())
            .encrypt_padded_mut::<Pkcs7>(&mut payload, len)
            .unwrap()
            .to_vec();
        let mut enc = b"v10".to_vec();
        enc.extend(ct);
        std::fs::create_dir_all(desktop_dir).unwrap();
        let conn = Connection::open(desktop_dir.join("Cookies")).unwrap();
        conn.execute_batch(
            "CREATE TABLE meta (key LONGVARCHAR NOT NULL UNIQUE PRIMARY KEY, value LONGVARCHAR);
             CREATE TABLE cookies (
                creation_utc INTEGER NOT NULL,
                host_key TEXT NOT NULL,
                name TEXT NOT NULL,
                value TEXT NOT NULL,
                encrypted_value BLOB NOT NULL,
                expires_utc INTEGER NOT NULL,
                last_access_utc INTEGER NOT NULL,
                last_update_utc INTEGER NOT NULL
             );",
        )
        .unwrap();
        conn.execute("INSERT INTO meta VALUES ('version', '24')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO cookies VALUES (1, '.claude.ai', 'sessionKey', '', ?1, 0, 1, 1)",
            [enc],
        )
        .unwrap();
    }

    #[test]
    fn signed_out_keychain_skips_cli_and_sets_signed_out_setup() {
        let dir = temp("signed-out-setup");
        let fake = Fake {
            keychain: CredentialLookup::SignedOut,
            claude: true,
            billing_default: true,
            ..Fake::default()
        };
        let mut f = ClaudeLimitsFetcher::new();
        let report = f.fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Auto, true));
        assert!(report.reading.is_none());
        assert_eq!(*fake.cli_runs.borrow(), 0);
        assert_eq!(report.setup, Some(ClaudeSetup::SignedOut));
        assert!(!report.needs_click);
        assert!(report.attempts.is_empty(), "{:?}", report.attempts);
        assert!(
            report
                .error()
                .as_deref()
                .is_some_and(|e| e.contains("claude auth login") && !e.contains("API billing")),
            "{:?}",
            report.error()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn signed_out_keychain_falls_back_silently_to_claude_desktop_and_caches_key() {
        let dir = temp("desktop-ok");
        let desktop_dir = dir.join("Claude");
        write_desktop_cookies_db(
            &desktop_dir,
            "sk-ant-sid01-DESKTOPCOOKIEVALUE",
            b"claude-pass",
        );
        let fake = Fake {
            keychain: CredentialLookup::SignedOut,
            desktop_passwords: Some(vec![b"claude-pass".to_vec()]),
            ..Fake::default()
        };
        let orgs = r#"[{"uuid":"22222222-aaaa-bbbb-cccc-000000000002","capabilities":["chat"]}]"#;
        fake.http
            .answers
            .borrow_mut()
            .extend([answer(200, orgs), answer(200, USAGE)]);
        let mut req = request(&dir, ClaudeLimitsSource::Auto, true);
        req.claude_desktop_dir = Some(desktop_dir);
        let mut f = ClaudeLimitsFetcher::new();
        let report = f.fetch_with(&fake, &req);
        assert_eq!(report.setup, None);
        assert!(!report.needs_click);
        assert_eq!(
            report.reading.as_ref().and_then(|r| r.source),
            Some(LimitSource::Web)
        );
        assert_eq!(*fake.desktop_keychain_reads.borrow(), 1);
        assert!(format!("{f:?}").contains("<in memory>"));

        // Second fetch in background reuses the cached derived key without reading Keychain again.
        req.user_action = false;
        req.keychain = KeychainAccess::Always;
        fake.http
            .answers
            .borrow_mut()
            .extend([answer(200, orgs), answer(200, USAGE)]);
        let report2 = f.fetch_with(&fake, &req);
        assert!(report2.reading.is_some());
        assert_eq!(*fake.desktop_keychain_reads.borrow(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn claude_desktop_fallback_failures_are_completely_silent() {
        let dir = temp("desktop-silent");
        let desktop_dir = dir.join("Claude");
        write_desktop_cookies_db(
            &desktop_dir,
            "sk-ant-sid01-DESKTOPCOOKIEVALUE",
            b"claude-pass",
        );

        for resp in [
            answer(403, "<title>Just a moment...</title>"),
            answer(401, ""),
            Response {
                status: 429,
                retry_after_secs: Some(120),
                cf_mitigated: false,
                body: Vec::new(),
            },
        ] {
            let fake = Fake {
                keychain: CredentialLookup::SignedOut,
                desktop_passwords: Some(vec![b"claude-pass".to_vec()]),
                ..Fake::default()
            };
            fake.http.answers.borrow_mut().push(resp);
            let mut req = request(&dir, ClaudeLimitsSource::Auto, true);
            req.claude_desktop_dir = Some(desktop_dir.clone());
            let report = ClaudeLimitsFetcher::new().fetch_with(&fake, &req);
            assert!(report.reading.is_none());
            assert_eq!(report.setup, Some(ClaudeSetup::SignedOut));
            assert!(report.attempts.is_empty(), "{:?}", report.attempts);
            let err = report.error().unwrap_or_default();
            assert!(
                !err.contains("Cloudflare")
                    && !err.contains("session key")
                    && !err.contains("429")
                    && !err.contains("slow down"),
                "{err}"
            );
        }

        // Denied Keychain or wrong password is equally silent.
        let fake = Fake {
            keychain: CredentialLookup::SignedOut,
            desktop_passwords: Some(vec![b"wrong-pass".to_vec()]),
            ..Fake::default()
        };
        let mut req = request(&dir, ClaudeLimitsSource::Auto, true);
        req.claude_desktop_dir = Some(desktop_dir);
        let report = ClaudeLimitsFetcher::new().fetch_with(&fake, &req);
        assert!(report.reading.is_none());
        assert_eq!(report.setup, Some(ClaudeSetup::SignedOut));
        assert!(report.attempts.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn claude_desktop_fallback_respects_keychain_policy_and_auto_only() {
        let dir = temp("desktop-policy");
        let desktop_dir = dir.join("Claude");
        write_desktop_cookies_db(
            &desktop_dir,
            "sk-ant-sid01-DESKTOPCOOKIEVALUE",
            b"claude-pass",
        );
        let fake = Fake {
            keychain: CredentialLookup::SignedOut,
            desktop_passwords: Some(vec![b"claude-pass".to_vec()]),
            ..Fake::default()
        };

        // Background with OnClick never asks Keychain for Desktop safe storage.
        let mut req = request(&dir, ClaudeLimitsSource::Auto, false);
        req.claude_desktop_dir = Some(desktop_dir.clone());
        let mut f = ClaudeLimitsFetcher::new();
        let _ = f.fetch_with(&fake, &req);
        assert_eq!(*fake.desktop_keychain_reads.borrow(), 0);

        // KeychainAccess::Never never asks Keychain even on click.
        req.user_action = true;
        req.keychain = KeychainAccess::Never;
        let _ = f.fetch_with(&fake, &req);
        assert_eq!(*fake.desktop_keychain_reads.borrow(), 0);

        // Explicit Oauth source never falls back to Desktop cookies.
        req.keychain = KeychainAccess::OnClick;
        req.source = ClaudeLimitsSource::Oauth;
        let report = f.fetch_with(&fake, &req);
        assert_eq!(*fake.desktop_keychain_reads.borrow(), 0);
        assert_eq!(report.setup, Some(ClaudeSetup::SignedOut));
        assert!(report.reading.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_sign_in_with_cli_not_signed_in_sets_no_sign_in_setup() {
        let dir = temp("no-signin-cli");
        let fake = Fake {
            keychain: CredentialLookup::Missing,
            claude: true,
            screen: Some(Err(ProbeError::NotSignedIn("not signed in".to_owned()))),
            ..Fake::default()
        };
        let mut f = ClaudeLimitsFetcher::new();
        let report = f.fetch_with(&fake, &request(&dir, ClaudeLimitsSource::Auto, true));
        assert_eq!(report.setup, Some(ClaudeSetup::NoSignIn));
        assert!(report.attempts.is_empty(), "{:?}", report.attempts);
        assert!(report.reading.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
