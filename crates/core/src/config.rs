//! User configuration shared by every client: extra protected processes, per-port
//! labels, pins, hidden ports, and tray-app settings.
//!
//! One JSON file in the OS config directory:
//!
//! | OS | Path |
//! |---|---|
//! | macOS | `~/Library/Application Support/yardmaster/config.json` |
//! | Linux | `$XDG_CONFIG_HOME/yardmaster/config.json` (default `~/.config/yardmaster/`) |
//! | Windows | `%APPDATA%\yardmaster\config.json` |
//!
//! Ports are keyed by [`port_key`] (`tcp:3000`) rather than by PID, because a pin or
//! label is about "whatever runs on 3000", which survives restarts.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::agent::Agent;
use crate::error::{Error, Result};
use crate::fsutil::set_aside;
use crate::model::Protocol;

/// Directory name under the OS config root. Renamed together with the project.
const DIR_NAME: &str = "yardmaster";
/// The directory before the 2026-10-03 rename; its config is read once and carried over.
const LEGACY_DIR_NAME: &str = "portkit";
const FILE_NAME: &str = "config.json";

/// Default global shortcut that toggles the popover. `Alt+Shift+P` avoids the common
/// editor command-palette binding (`Cmd/Ctrl+Shift+P`).
pub const DEFAULT_SHORTCUT: &str = "Alt+Shift+P";

/// Colour scheme of the popover.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// Follow the OS.
    #[default]
    System,
    /// Always light.
    Light,
    /// Always dark.
    Dark,
}

/// Accent colour preset. The app maps each to a hue; amber is the brand default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    /// Brand amber, the "port LED".
    #[default]
    Amber,
    /// Blue.
    Blue,
    /// Green.
    Green,
    /// Violet.
    Violet,
    /// Rose.
    Rose,
    /// Teal.
    Teal,
    /// Neutral grey; no colour at all.
    Graphite,
}

/// Type scale step for the popover.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextSize {
    /// About 8 % smaller.
    Small,
    /// Default.
    #[default]
    Medium,
    /// About 10 % larger.
    Large,
}

/// Weight of titles and port numbers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextWeight {
    /// Titles regular, ports medium.
    Light,
    /// Titles medium, ports semibold.
    #[default]
    Regular,
    /// Titles semibold, ports bold.
    Bold,
}

/// Shape of the menu-bar / tray glyph.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrayIcon {
    /// The brand mark: a mower on a patch of lawn. Configs written before the mark
    /// changed say `"ring"`.
    #[default]
    #[serde(alias = "ring")]
    Mark,
    /// A plain dot.
    Dot,
}

/// What the number next to the tray glyph counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrayCount {
    /// No number.
    Off,
    /// Every port shown in the list by default.
    #[default]
    All,
    /// Dev servers only.
    Dev,
}

/// One thing the menu-bar item can show. The item draws its slots left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MenuModule {
    /// The brand glyph ([`TrayIcon`]), with the attention badge.
    Mark,
    /// Live agent sessions: running, and waiting for the user.
    Agents,
    /// Ports shown in the list by default.
    Ports,
    /// Dev servers only.
    DevPorts,
    /// Tokens every agent used since local midnight.
    Tokens,
    /// Claude Code's plan limit (relayed from its statusLine).
    ClaudeLimit,
    /// Codex's plan limit (from its session files).
    CodexLimit,
    /// Free space on the home volume. In no default slot set.
    Disk,
}

/// How a slot draws its value. `Bars` and `Ring` apply to limits only; other modules
/// draw them as `Stacked`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotStyle {
    /// One line: `CC 13%`.
    Text,
    /// A small label over the value.
    #[default]
    Stacked,
    /// A small label over two thin bars (shortest window over the longest).
    Bars,
    /// A ring for the shortest window, then its value.
    Ring,
}

/// Where Yardmaster reads Claude Code's plan limits from. Every source writes the same
/// reading; the statusLine relay is accepted whatever this says. The order and the
/// sources follow CodexBar (steipete/CodexBar, MIT): Auto tries OAuth, then the CLI,
/// then the web session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClaudeLimitsSource {
    /// OAuth, then the CLI, then the web session; the first that answers wins.
    #[default]
    Auto,
    /// Anthropic's usage endpoint with Claude Code's own sign-in.
    Oauth,
    /// claude.ai's usage endpoint with a session cookie the user pasted.
    Web,
    /// Claude Code's `/usage` screen, read from a terminal Yardmaster opens.
    Cli,
    /// No active source: only the statusLine relay.
    Off,
}

/// Where Yardmaster reads Cursor's plan usage from. Cursor keeps no usage on disk, so
/// a reading means asking `cursor.com`; nothing is asked until the user picks a source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorLimitsSource {
    /// Not asked.
    #[default]
    Off,
    /// The Cursor app's own sign-in (its `state.vscdb`), read when a reading is due.
    App,
    /// A `WorkosCursorSessionToken` cookie the user pasted.
    Cookie,
}

/// When Yardmaster may read the macOS Keychain: Claude Code's sign-in, and the key
/// Cursor 3.27+ encrypts its sign-in with ("Cursor Safe Storage"). Reading it can show
/// a system prompt; elsewhere neither is in a Keychain and this is not asked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeychainAccess {
    /// Never: Claude Code's OAuth works only where the sign-in is a file, and Cursor's
    /// encrypted sign-in is not opened.
    Never,
    /// Only when the user clicks Refresh (or picks a source); the token (or Cursor's
    /// key) is then kept in memory until the app quits.
    #[default]
    OnClick,
    /// Whenever a reading is due.
    Always,
}

/// How often Claude Code's limits are fetched from an active source. The CLI source
/// runs at most every 15 minutes in the background whatever this says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitsRefresh {
    /// Only on Refresh.
    Manual,
    /// Every minute.
    OneMinute,
    /// Every two minutes.
    TwoMinutes,
    /// Every five minutes.
    #[default]
    FiveMinutes,
    /// Every fifteen minutes.
    FifteenMinutes,
    /// Every thirty minutes.
    ThirtyMinutes,
}

impl LimitsRefresh {
    /// The interval in seconds, `None` for [`LimitsRefresh::Manual`].
    #[must_use]
    pub fn seconds(self) -> Option<u64> {
        match self {
            Self::Manual => None,
            Self::OneMinute => Some(60),
            Self::TwoMinutes => Some(120),
            Self::FiveMinutes => Some(300),
            Self::FifteenMinutes => Some(900),
            Self::ThirtyMinutes => Some(1800),
        }
    }
}

/// How often the Hygiene secret scan runs in the background. Off by default; a manual
/// scan in the Hygiene tab works either way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HygieneScan {
    /// Only when the user clicks Scan now.
    #[default]
    Off,
    /// Every six hours.
    SixHours,
    /// Once a day.
    Daily,
    /// Once a week.
    Weekly,
}

impl HygieneScan {
    /// The interval in seconds, `None` for [`HygieneScan::Off`].
    #[must_use]
    pub fn seconds(self) -> Option<u64> {
        const HOUR: u64 = 60 * 60;
        match self {
            Self::Off => None,
            Self::SixHours => Some(6 * HOUR),
            Self::Daily => Some(24 * HOUR),
            Self::Weekly => Some(7 * 24 * HOUR),
        }
    }
}

/// When Reclaim moves safe dev data to the Trash by itself. Only targets the user
/// ticked (`AppSettings::auto_clean_targets`) and only the safe class are ever moved,
/// and only while the app runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoClean {
    /// Never; Quick clean is a click.
    #[default]
    Off,
    /// Once a day.
    Daily,
    /// Once a week.
    Weekly,
    /// Once a month (30 days).
    Monthly,
    /// When free space falls under `AppSettings::low_space_gb`, at most once a day.
    LowSpace,
}

/// The span the Spotlight page's impact box sums over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpactRange {
    /// Since local midnight.
    Today,
    /// The last 7 days.
    Week,
    /// The last 30 days.
    Month,
    /// Everything since the feature was turned on.
    #[default]
    Total,
}

/// The Spotlight page (macOS): which folders the user keeps out of Spotlight's index.
/// The folders themselves change only on an explicit apply (`yardmaster-space`'s
/// `spotlight::apply`); these settings are the user's choice, never the applied state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpotlightSettings {
    /// The feature's main switch. Off by default; turning it off removes every folder
    /// Yardmaster added to Spotlight's privacy list (after a preview).
    pub enabled: bool,
    /// Absolute folders the user chose to keep out of the index. Empty by default; the
    /// app's first Turn on fills it with the recommended folders for review.
    pub chosen: Vec<String>,
    /// Absolute folders the user added by hand, listed under "Your folders".
    pub extra_paths: Vec<String>,
    /// Sample Spotlight's processes once a minute for the impact box. On by default;
    /// the samples stay on this Mac.
    pub sample: bool,
    /// The span the impact box sums over.
    pub impact_range: ImpactRange,
}

impl Default for SpotlightSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            chosen: Vec::new(),
            extra_paths: Vec::new(),
            sample: true,
            impact_range: ImpactRange::Total,
        }
    }
}

/// When Reclaim measures dev data in the background, so its page opens with recent
/// sizes. A background scan uses few walker threads; Measure again works either way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReclaimScan {
    /// Only when the user asks (Measure again, or opening Reclaim with nothing measured).
    Off,
    /// Once, shortly after the app starts.
    Launch,
    /// Shortly after the app starts when the last scan is more than a day old, then
    /// once a day.
    #[default]
    Daily,
    /// Shortly after the app starts when the last scan is more than six hours old,
    /// then every six hours.
    #[serde(rename = "every_6_hours")]
    Every6Hours,
}

/// Allowed range for [`AppSettings::low_space_gb`].
pub const LOW_SPACE_GB_RANGE: std::ops::RangeInclusive<u16> = 1..=1000;
/// Default for [`AppSettings::low_space_gb`].
pub const DEFAULT_LOW_SPACE_GB: u16 = 15;
/// Allowed range for [`AppSettings::reclaim_worth_gb`] and
/// [`AppSettings::reclaim_growth_gb`].
pub const RECLAIM_NOTICE_GB_RANGE: std::ops::RangeInclusive<u16> = 1..=1000;
/// Default for [`AppSettings::reclaim_worth_gb`].
pub const DEFAULT_RECLAIM_WORTH_GB: u16 = 10;
/// Default for [`AppSettings::reclaim_growth_gb`].
pub const DEFAULT_RECLAIM_GROWTH_GB: u16 = 5;

/// Whether a limit meter shows what is used or what is left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LimitsShow {
    /// `43% used`, the bar fills as it is used.
    #[default]
    Used,
    /// `57% left`, the bar empties as it is used.
    Left,
}

/// How a limit's reset time is written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResetStyle {
    /// `Resets in 2h 13m`.
    #[default]
    Countdown,
    /// `Resets 16:00`, `Resets Thu 22 Oct`.
    Clock,
}

/// How a limit window is drawn in the main window (Usage cards, the Now tile).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LimitStyle {
    /// A ring gauge with the percentage inside.
    #[default]
    Ring,
    /// A horizontal bar with a tick where an even spread would be.
    Bar,
    /// The percentage as a figure, no graphic.
    Number,
}

/// Which limit windows the popover's Now tab shows per tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LimitWindows {
    /// The one window nearest its limit, per tool: one line each.
    #[default]
    Closest,
    /// Every window the user did not hide.
    All,
}

/// One slot of the menu-bar item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MenuSlot {
    /// What it shows.
    pub module: MenuModule,
    /// How it shows it (ignored by [`MenuModule::Mark`]).
    #[serde(default)]
    pub style: SlotStyle,
}

impl MenuSlot {
    /// A slot in the default style.
    #[must_use]
    pub fn new(module: MenuModule, style: SlotStyle) -> Self {
        Self { module, style }
    }
}

/// `menu_bar` without the slots this version does not know.
fn known_slots<'de, D>(deserializer: D) -> std::result::Result<Option<Vec<MenuSlot>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Slot {
        Known(MenuSlot),
        Unknown(serde::de::IgnoredAny),
    }
    let slots: Option<Vec<Slot>> = Option::deserialize(deserializer)?;
    Ok(slots.map(|list| {
        list.into_iter()
            .filter_map(|s| match s {
                Slot::Known(slot) => Some(slot),
                Slot::Unknown(_) => None,
            })
            .collect()
    }))
}

/// Assistant opened by "Ask about this port".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Assistant {
    /// claude.ai
    #[default]
    Claude,
    /// chatgpt.com
    #[serde(rename = "chatgpt")]
    ChatGpt,
    /// perplexity.ai
    Perplexity,
}

/// Search engine opened by "Search the web".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchEngine {
    /// duckduckgo.com
    #[default]
    #[serde(rename = "duckduckgo")]
    DuckDuckGo,
    /// google.com
    Google,
    /// kagi.com
    Kagi,
}

/// Allowed popover width in logical pixels.
pub const WINDOW_WIDTH_RANGE: std::ops::RangeInclusive<u16> = 340..=560;
/// Allowed popover height in logical pixels.
pub const WINDOW_HEIGHT_RANGE: std::ops::RangeInclusive<u16> = 360..=900;
/// Allowed panel opacity in percent.
pub const PANEL_OPACITY_RANGE: std::ops::RangeInclusive<u8> = 70..=100;
/// Default popover width.
pub const DEFAULT_WINDOW_WIDTH: u16 = 400;
/// Default popover height.
pub const DEFAULT_WINDOW_HEIGHT: u16 = 520;
/// Default panel opacity in percent.
pub const DEFAULT_PANEL_OPACITY: u8 = 95;

/// [`AppSettings::language`] value that follows the OS language.
pub const SYSTEM_LANGUAGE: &str = "system";

/// A BCP 47-shaped tag (`en`, `pt-BR`, `zh-Hant-TW`): ASCII letters and digits in
/// hyphen-separated parts of 1 to 8, starting with 2 or 3 letters. Anything else in the
/// file is reset to [`SYSTEM_LANGUAGE`] by [`AppSettings::clamped`].
fn is_language_tag(tag: &str) -> bool {
    if tag == SYSTEM_LANGUAGE {
        return true;
    }
    let mut parts = tag.split('-');
    let first_ok = parts
        .next()
        .is_some_and(|p| (2..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphabetic()));
    first_ok
        && tag.len() <= 35
        && parts.all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Tray-app preferences. Stored in the shared file so a future CLI `config` command can
/// edit them too. Fields missing from the file get their defaults; a value this version
/// does not know makes the whole file fail to load (see [`Config::load`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)] // a settings struct: each flag is a toggle in the UI
pub struct AppSettings {
    /// Global shortcut that toggles the popover; `None` disables it.
    pub shortcut: Option<String>,
    /// Notify when a new dev port appears while the popover is hidden. Off by default.
    pub notify_new_ports: bool,
    /// Notify when a listener becomes an orphan (agent session ended, cwd deleted). Off
    /// by default; the glyph's attention dot (`tray_attention`) still marks it.
    pub notify_orphans: bool,
    /// Notify when an agent session finishes its turn or starts waiting for the user.
    pub notify_agents: bool,
    /// Notify when a plan limit window passes 80 % and 90 %, once each per window.
    pub notify_quota: bool,
    /// How often the Hygiene secret scan runs in the background; off by default.
    pub hygiene_scan: HygieneScan,
    /// Notify when a scheduled Hygiene scan finds high-confidence credentials it had not
    /// seen before (never on the first scan, never with the credential in the text).
    pub notify_hygiene: bool,
    /// When Reclaim cleans safe dev data by itself; off by default.
    pub auto_clean: AutoClean,
    /// Catalog target ids auto clean may move (`npm`, `xcode-derived-data`). Empty by
    /// default; a target that is not in the safe class is never moved.
    pub auto_clean_targets: Vec<String>,
    /// Free space, in GB, under which the home volume counts as low: auto clean's
    /// `LowSpace` trigger and the low-space notice. See [`LOW_SPACE_GB_RANGE`].
    pub low_space_gb: u16,
    /// Notify once when free space on the home volume falls under `low_space_gb`. Off by
    /// default, like every Reclaim notice.
    pub notify_low_space: bool,
    /// Notify once when what Reclaim can clean safely (in all, or one target alone)
    /// passes `reclaim_worth_gb`; again only after it fell back well under it. Off by
    /// default.
    pub notify_reclaim_worth: bool,
    /// The "worth cleaning" size, in GB. See [`RECLAIM_NOTICE_GB_RANGE`].
    pub reclaim_worth_gb: u16,
    /// Notify once a day when dev data grew by more than `reclaim_growth_gb` since the
    /// day before, in the recorded growth history. Off by default.
    pub notify_reclaim_growth: bool,
    /// The "fast growth" size, in GB per day. See [`RECLAIM_NOTICE_GB_RANGE`].
    pub reclaim_growth_gb: u16,
    /// Look for project build output in the folders agents were started in.
    pub reclaim_agent_folders: bool,
    /// More folders to look for project build output in (absolute, `~` allowed). The
    /// home folder itself and folders above it are ignored.
    pub reclaim_roots: Vec<String>,
    /// Folders Reclaim never offers (absolute, `~` allowed): an item inside one, or
    /// one that holds one, is kept with the reason "You excluded this folder", in scans,
    /// Quick clean, auto clean, and the CLI alike.
    pub reclaim_exclude: Vec<String>,
    /// Offer installers and archives in Downloads that are 30 days old; off by default.
    pub reclaim_downloads: bool,
    /// When Reclaim measures in the background; daily by default.
    pub reclaim_scan: ReclaimScan,
    /// Show system and editor helper ports without toggling.
    pub show_hidden: bool,
    /// Light, dark, or follow the OS.
    pub theme: Theme,
    /// Accent colour preset.
    pub accent: Accent,
    /// Popover surface opacity in percent, see [`PANEL_OPACITY_RANGE`].
    pub panel_opacity: u8,
    /// Type scale.
    pub text_size: TextSize,
    /// Weight of titles and port numbers.
    pub text_weight: TextWeight,
    /// Popover width in logical pixels, see [`WINDOW_WIDTH_RANGE`].
    pub window_width: u16,
    /// Popover height in logical pixels, see [`WINDOW_HEIGHT_RANGE`].
    pub window_height: u16,
    /// Shape of the tray glyph.
    pub tray_icon: TrayIcon,
    /// What the number next to the glyph counts. Only read while `menu_bar` is unset
    /// (settings from before the menu-bar modules); see [`AppSettings::menu_bar`].
    pub tray_count: TrayCount,
    /// The menu-bar item's slots in order, as the user arranged them; `None` until they
    /// do. Read it through [`AppSettings::menu_bar`]. Slots a later version added are
    /// skipped on load rather than failing the whole file.
    #[serde(deserialize_with = "known_slots")]
    pub menu_bar: Option<Vec<MenuSlot>>,
    /// Briefly pulse the glyph when the count changes.
    pub tray_pulse: bool,
    /// Mark the glyph with a dot while a server is orphaned or reachable from the LAN, an
    /// agent session is waiting for the user, or an ended session left processes running.
    pub tray_attention: bool,
    /// Draw agent icons in each vendor's colour; `false` draws them in the ink colour.
    pub colored_agent_icons: bool,
    /// Assistant for "Ask about this port".
    pub assistant: Assistant,
    /// Search engine for "Search the web".
    pub search_engine: SearchEngine,
    /// Where Claude Code's plan limits come from.
    pub claude_limits_source: ClaudeLimitsSource,
    /// When the macOS Keychain may be read (Claude Code's sign-in, Cursor's key).
    pub keychain_access: KeychainAccess,
    /// How often an active limits source is asked.
    pub limits_refresh: LimitsRefresh,
    /// Used or left on the limit meters.
    pub limits_show: LimitsShow,
    /// Countdown or clock time for resets.
    pub reset_style: ResetStyle,
    /// Show whether a window is used faster or slower than its time passes.
    pub show_pace: bool,
    /// Where Cursor's plan usage comes from; off until the user picks a source.
    pub cursor_limits_source: CursorLimitsSource,
    /// Ask ChatGPT, with Codex's own sign-in, how many limit resets are left. Off by
    /// default.
    pub codex_resets: bool,
    /// Ask the Gemini app's local agent server (Antigravity, on `127.0.0.1`) for its
    /// quota while it runs. Off by default.
    pub gemini_local_limits: bool,
    /// Ask gemini.google.com for the Gemini app's usage with a cookie the user pasted.
    /// Off by default.
    pub gemini_web_limits: bool,
    /// Run the `agy` CLI that ships with the Gemini app (`agy -p /usage`) for the same
    /// quota while the Gemini app is closed. Off by default.
    pub gemini_cli_limits: bool,
    /// Show estimated API list prices for the tokens in Usage, from LiteLLM's public
    /// price table (downloaded only while this is on: when turned on, on a click, and at
    /// most once a day in the background unless refreshes are Manual). Off by default;
    /// nothing about the user's usage is sent.
    pub prices_enabled: bool,
    /// Look for a new Yardmaster release in the background: one GET of the signed
    /// `latest.json` on GitHub a few minutes after launch and then at most once a day.
    /// On by default; when off, the app checks only when the user clicks "Check for
    /// updates". Nothing about the user is sent, and nothing installs without a click.
    pub update_check: bool,
    /// Tools in the order the user arranged their limits cards, by agent id
    /// (`claude-code`, `codex`, `cursor`, …). Unknown ids are ignored; tools not listed
    /// keep their default order after the listed ones.
    pub limits_order: Vec<String>,
    /// Tools whose limits card the user hid, by agent id; they collapse into a
    /// "Hidden" line from which they can be shown again.
    pub limits_hidden: Vec<String>,
    /// Limit bars in the order the user arranged them inside their card, as
    /// `<agent id>/<window key>` (`claude-code/10080:Fable`, `gemini-cli/300:Gemini
    /// models`). Within a card, listed bars come first in this order, the rest after in
    /// their default order; unknown ids are ignored.
    pub limits_windows_order: Vec<String>,
    /// Limit bars the user hid, by the same ids; the card lists them on one "Hidden"
    /// line from which they can be shown again.
    pub limits_windows_hidden: Vec<String>,
    /// How the Usage view draws each limit window.
    pub usage_limit_style: LimitStyle,
    /// How the Now tab's former Limits tile drew each limit window. Kept so older
    /// configuration files still load; "Usage & limits" draws thin meters only.
    pub now_limit_style: LimitStyle,
    /// The Now tab's tiles in the order the user arranged them, by id (`agents`,
    /// `usage`, `disk`, `sessions`, `ports`; later versions add more; the app reads the
    /// older `limits` and `tokens` as `usage`). Unknown ids are ignored; tiles not
    /// listed follow in their default order.
    pub now_tiles: Vec<String>,
    /// Now tiles the user hid, by the same ids.
    pub now_tiles_hidden: Vec<String>,
    /// Tools hidden from the Now tab's Limits tile only, by agent id; the popover and
    /// Usage keep them (those follow `limits_hidden`).
    pub now_limits_hidden: Vec<String>,
    /// Limit bars hidden from the Now tab's Limits tile only, as `<agent id>/<window
    /// key>`; the popover and Usage keep them (those follow `limits_windows_hidden`).
    pub now_windows_hidden: Vec<String>,
    /// Show the Now summary as the first tab of the tray popover. On by default.
    pub popover_now: bool,
    /// The popover Now tab's sections in the user's order, by id (`agents`, `usage`,
    /// `disk`; the app reads the older `limits` and `tokens` as `usage`). Unknown ids
    /// are ignored; sections not listed follow in their default order.
    pub popover_sections: Vec<String>,
    /// Popover Now sections the user hid, by the same ids.
    pub popover_sections_hidden: Vec<String>,
    /// Popover Now sections folded to their title line, by the same ids.
    pub popover_sections_collapsed: Vec<String>,
    /// Which windows the popover's "Usage & limits" rows show when it opens: the closest
    /// only (a row opens to every window) or all.
    pub popover_limit_windows: LimitWindows,
    /// How the popover's former Limits section drew each window. Kept so older
    /// configuration files still load; "Usage & limits" draws thin meters only.
    pub popover_limit_style: LimitStyle,
    /// Tools hidden from the popover's Now Limits section only, by agent id.
    pub popover_limits_hidden: Vec<String>,
    /// Limit windows hidden from the popover's Now Limits section only, as `<agent
    /// id>/<window key>`.
    pub popover_windows_hidden: Vec<String>,
    /// Show the pace line (`8% in reserve · Lasts until reset`) under each window in the
    /// popover's Now Limits section, when `show_pace` sent one.
    pub popover_pace: bool,
    /// Keep the main window's sidebar open with its labels. Off by default: the sidebar
    /// is a rail of icons that opens over the view while the pointer is on it.
    pub sidebar_pinned: bool,
    /// Agents whose column the Config → Skills matrix hides. Empty (every installed
    /// agent that loads skills is shown) by default.
    pub skills_hidden_agents: Vec<Agent>,
    /// Claude Code's data folder when it is not `~/.claude` and the app cannot see the
    /// `CLAUDE_CONFIG_DIR` the user's shell sets (an app opened from the Dock or a
    /// desktop launcher gets no shell profile). `None` (the default) follows
    /// `CLAUDE_CONFIG_DIR`, else `~/.claude`. A `CLAUDE_CONFIG_DIR` the app inherits wins.
    pub claude_config_dir: Option<String>,
    /// Interface language: a BCP 47 tag the app ships (`en`, `tr`, `pt-BR`), or
    /// `system` (the default) for the OS language. The app falls back to English for a
    /// language it does not offer; only the app's own text is translated.
    pub language: String,
    /// The Spotlight page (macOS only; ignored elsewhere).
    pub spotlight: SpotlightSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            shortcut: Some(DEFAULT_SHORTCUT.to_string()),
            notify_new_ports: false,
            notify_orphans: false,
            notify_agents: true,
            notify_quota: true,
            hygiene_scan: HygieneScan::Off,
            notify_hygiene: true,
            auto_clean: AutoClean::Off,
            auto_clean_targets: Vec::new(),
            low_space_gb: DEFAULT_LOW_SPACE_GB,
            notify_low_space: false,
            notify_reclaim_worth: false,
            reclaim_worth_gb: DEFAULT_RECLAIM_WORTH_GB,
            notify_reclaim_growth: false,
            reclaim_growth_gb: DEFAULT_RECLAIM_GROWTH_GB,
            reclaim_agent_folders: true,
            reclaim_roots: Vec::new(),
            reclaim_exclude: Vec::new(),
            reclaim_downloads: false,
            reclaim_scan: ReclaimScan::Daily,
            show_hidden: false,
            theme: Theme::System,
            accent: Accent::Amber,
            panel_opacity: DEFAULT_PANEL_OPACITY,
            text_size: TextSize::Medium,
            text_weight: TextWeight::Regular,
            window_width: DEFAULT_WINDOW_WIDTH,
            window_height: DEFAULT_WINDOW_HEIGHT,
            tray_icon: TrayIcon::Mark,
            tray_count: TrayCount::All,
            menu_bar: None,
            tray_pulse: true,
            tray_attention: true,
            colored_agent_icons: true,
            assistant: Assistant::Claude,
            search_engine: SearchEngine::DuckDuckGo,
            claude_limits_source: ClaudeLimitsSource::Auto,
            keychain_access: KeychainAccess::OnClick,
            limits_refresh: LimitsRefresh::FiveMinutes,
            limits_show: LimitsShow::Used,
            reset_style: ResetStyle::Countdown,
            show_pace: true,
            cursor_limits_source: CursorLimitsSource::Off,
            codex_resets: false,
            gemini_local_limits: false,
            gemini_web_limits: false,
            gemini_cli_limits: false,
            prices_enabled: false,
            update_check: true,
            limits_order: Vec::new(),
            limits_hidden: Vec::new(),
            limits_windows_order: Vec::new(),
            limits_windows_hidden: Vec::new(),
            usage_limit_style: LimitStyle::Ring,
            now_limit_style: LimitStyle::Bar,
            now_tiles: Vec::new(),
            now_tiles_hidden: Vec::new(),
            now_limits_hidden: Vec::new(),
            now_windows_hidden: Vec::new(),
            popover_now: true,
            popover_sections: Vec::new(),
            popover_sections_hidden: Vec::new(),
            popover_sections_collapsed: Vec::new(),
            popover_limit_windows: LimitWindows::Closest,
            popover_limit_style: LimitStyle::Bar,
            popover_limits_hidden: Vec::new(),
            popover_windows_hidden: Vec::new(),
            popover_pace: true,
            sidebar_pinned: false,
            skills_hidden_agents: Vec::new(),
            claude_config_dir: None,
            language: SYSTEM_LANGUAGE.to_owned(),
            spotlight: SpotlightSettings::default(),
        }
    }
}

impl AppSettings {
    /// The menu-bar slots to draw: the user's list, or, before they made one, the mark
    /// and the port count `tray_count` asked for. Each module at most once; the list is
    /// never empty (an empty one shows the mark, since the item cannot be blank).
    #[must_use]
    pub fn menu_bar(&self) -> Vec<MenuSlot> {
        let list = self.menu_bar.clone().unwrap_or_else(|| {
            let mut slots = vec![MenuSlot::new(MenuModule::Mark, SlotStyle::Text)];
            match self.tray_count {
                TrayCount::Off => {}
                TrayCount::All => slots.push(MenuSlot::new(MenuModule::Ports, SlotStyle::Text)),
                TrayCount::Dev => {
                    slots.push(MenuSlot::new(MenuModule::DevPorts, SlotStyle::Text));
                }
            }
            slots
        });
        let mut seen = Vec::new();
        let mut out: Vec<MenuSlot> = list
            .into_iter()
            .filter(|s| {
                let new = !seen.contains(&s.module);
                seen.push(s.module);
                new
            })
            .collect();
        if out.is_empty() {
            out.push(MenuSlot::new(MenuModule::Mark, SlotStyle::Text));
        }
        out
    }

    /// Pull numeric fields back into their allowed ranges. Applied on load and on every
    /// update so a hand-edited file cannot produce a 10-pixel popover.
    #[must_use]
    pub fn clamped(mut self) -> Self {
        self.window_width = self
            .window_width
            .clamp(*WINDOW_WIDTH_RANGE.start(), *WINDOW_WIDTH_RANGE.end());
        self.window_height = self
            .window_height
            .clamp(*WINDOW_HEIGHT_RANGE.start(), *WINDOW_HEIGHT_RANGE.end());
        self.panel_opacity = self
            .panel_opacity
            .clamp(*PANEL_OPACITY_RANGE.start(), *PANEL_OPACITY_RANGE.end());
        self.low_space_gb = self
            .low_space_gb
            .clamp(*LOW_SPACE_GB_RANGE.start(), *LOW_SPACE_GB_RANGE.end());
        let notice = (
            *RECLAIM_NOTICE_GB_RANGE.start(),
            *RECLAIM_NOTICE_GB_RANGE.end(),
        );
        self.reclaim_worth_gb = self.reclaim_worth_gb.clamp(notice.0, notice.1);
        self.reclaim_growth_gb = self.reclaim_growth_gb.clamp(notice.0, notice.1);
        if !is_language_tag(&self.language) {
            SYSTEM_LANGUAGE.clone_into(&mut self.language);
        }
        self.spotlight.chosen = clean_folders(std::mem::take(&mut self.spotlight.chosen));
        self.spotlight.extra_paths = clean_folders(std::mem::take(&mut self.spotlight.extra_paths));
        self
    }
}

/// The most folders a Spotlight list in the settings keeps.
pub const SPOTLIGHT_MAX_FOLDERS: usize = 500;

/// Absolute paths only (`/` itself and `.` / `..` components dropped), without a
/// trailing slash, each once, at most [`SPOTLIGHT_MAX_FOLDERS`].
fn clean_folders(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in list {
        let trimmed = raw.trim_end_matches('/');
        let path = std::path::Path::new(trimmed);
        // `Path::components` drops `.` silently, so look at the raw segments.
        let plain = !trimmed.split('/').any(|seg| seg == "." || seg == "..");
        if !path.is_absolute() || trimmed.is_empty() || !plain || trimmed.contains('\0') {
            continue;
        }
        if !out.iter().any(|p| p == trimmed) {
            out.push(trimmed.to_owned());
        }
        if out.len() == SPOTLIGHT_MAX_FOLDERS {
            break;
        }
    }
    out
}

/// Everything the user can persist.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Extra case-insensitive substrings that make a process protected, on top of the
    /// built-in list in [`crate::kill::PROTECTED_SUBSTRINGS`].
    pub protected: Vec<String>,
    /// `port_key` → user label shown instead of the detected title.
    pub labels: BTreeMap<String, String>,
    /// Ports pinned to the top of the list.
    pub pins: BTreeSet<String>,
    /// Ports the user hid explicitly.
    pub hidden: BTreeSet<String>,
    /// Tray-app settings.
    pub app: AppSettings,
    /// What the `yardmaster-mcp` server offers agents.
    pub mcp: McpSettings,
}

/// Settings of Yardmaster's own MCP server, read once when it starts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpSettings {
    /// Tool names the server does not offer (e.g. `kill_port`). Empty (every tool on)
    /// by default; unknown names are ignored.
    pub disabled_tools: BTreeSet<String>,
}

impl McpSettings {
    /// Whether the server offers `tool`.
    #[must_use]
    pub fn enabled(&self, tool: &str) -> bool {
        !self.disabled_tools.contains(tool)
    }
}

/// Key used for labels, pins, and hidden entries, e.g. `tcp:3000`.
#[must_use]
pub fn port_key(protocol: Protocol, port: u16) -> String {
    let proto = match protocol {
        Protocol::Tcp => "tcp",
        Protocol::Udp => "udp",
    };
    format!("{proto}:{port}")
}

/// Location of the config file for this user, or `None` when no home directory is known.
#[must_use]
pub fn config_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join(FILE_NAME))
}

/// Directory for data the app owns (the Reclaim archive), or `None` when no home
/// directory is known. Not the config directory on Linux and Windows, because archived
/// sessions are large and must not roam:
///
/// | OS | Path |
/// |---|---|
/// | macOS | `~/Library/Application Support/yardmaster/` |
/// | Linux | `$XDG_DATA_HOME/yardmaster/` (default `~/.local/share/yardmaster/`) |
/// | Windows | `%LOCALAPPDATA%\yardmaster\` |
///
/// `YARDMASTER_DATA_DIR` overrides it (tests).
#[must_use]
pub fn data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("YARDMASTER_DATA_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    #[cfg(target_os = "macos")]
    {
        home().map(|h| h.join("Library/Application Support").join(DIR_NAME))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join("AppData/Local")))
            .map(|d| d.join(DIR_NAME))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".local/share")))
            .map(|d| d.join(DIR_NAME))
    }
}

fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("YARDMASTER_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    #[cfg(target_os = "macos")]
    {
        home().map(|h| h.join("Library/Application Support").join(DIR_NAME))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join("AppData/Roaming")))
            .map(|d| d.join(DIR_NAME))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".config")))
            .map(|d| d.join(DIR_NAME))
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|d| !d.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|d| !d.is_empty()))
        .map(PathBuf::from)
}

impl Config {
    /// Load from the default path. A missing file yields the defaults.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Config`] when the file exists but cannot be read or parsed; a
    /// corrupt file is reported rather than silently replaced.
    pub fn load() -> Result<Self> {
        let Some(path) = config_path() else {
            return Ok(Self::default());
        };
        let overridden = std::env::var_os("YARDMASTER_CONFIG_DIR").is_some_and(|d| !d.is_empty());
        let legacy = path
            .parent()
            .and_then(Path::parent)
            .map(|root| root.join(LEGACY_DIR_NAME).join(FILE_NAME))
            .filter(|_| !overridden);
        Self::load_or_carry_over(&path, legacy.as_deref())
    }

    /// Load `path`; when it does not exist but `legacy` does, load that and save it to
    /// `path` (best effort: a failed save still returns the loaded config, and the
    /// legacy file is left in place).
    fn load_or_carry_over(path: &Path, legacy: Option<&Path>) -> Result<Self> {
        match legacy {
            Some(old) if !path.exists() && old.is_file() => {
                let config = Self::load_from(old)?;
                let _ = config.save_to(path);
                Ok(config)
            }
            _ => Self::load_from(path),
        }
    }

    /// Load from an explicit path. A missing file yields the defaults.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Config`] when the file exists but cannot be read or parsed.
    pub fn load_from(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(|mut c: Self| {
                    c.app = c.app.clamped();
                    c.protected.retain(|s| !s.trim().is_empty());
                    c
                })
                .map_err(|e| Error::Config(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(Error::Config(format!("{}: {e}", path.display()))),
        }
    }

    /// Save to the default path, creating the directory if needed.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Config`] when no config directory is known or the write fails.
    pub fn save(&self) -> Result<()> {
        let path = config_path().ok_or_else(|| Error::Config("no config directory".into()))?;
        self.save_to(&path)
    }

    /// Save to an explicit path atomically (write a sibling temp file, then rename).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Config`] when the directory cannot be created or the write fails.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| Error::Config(format!("{}: no parent directory", path.display())))?;
        fs::create_dir_all(dir).map_err(|e| Error::Config(format!("{}: {e}", dir.display())))?;
        let mut normalized = self.clone();
        normalized.app = normalized.app.clamped();
        normalized.protected.retain(|s| !s.trim().is_empty());
        let json =
            serde_json::to_vec_pretty(&normalized).map_err(|e| Error::Config(e.to_string()))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| Error::Config(format!("{}: {e}", tmp.display())))?;
        fs::rename(&tmp, path).map_err(|e| Error::Config(format!("{}: {e}", path.display())))
    }

    /// Move a file [`Config::load_from`] could not read out of the way before something
    /// else is saved to `path`: it is renamed to `config.json.bad` (`.bad.1`, … when
    /// taken), never deleted. Returns its new path, or `None` when `path` does not exist.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Config`] when the file cannot be renamed; the caller must then
    /// not save over it.
    pub fn set_aside(path: &Path) -> Result<Option<PathBuf>> {
        match set_aside(path, FILE_NAME) {
            Ok(kept) => Ok(Some(kept)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::Config(format!("{}: {e}", path.display()))),
        }
    }

    /// User label for a port, if any.
    #[must_use]
    pub fn label(&self, protocol: Protocol, port: u16) -> Option<&str> {
        self.labels
            .get(&port_key(protocol, port))
            .map(String::as_str)
    }

    /// Whether the port is pinned.
    #[must_use]
    pub fn is_pinned(&self, protocol: Protocol, port: u16) -> bool {
        self.pins.contains(&port_key(protocol, port))
    }

    /// Whether the user hid the port.
    #[must_use]
    pub fn is_hidden(&self, protocol: Protocol, port: u16) -> bool {
        self.hidden.contains(&port_key(protocol, port))
    }

    /// Set or clear (empty / whitespace) a label. Returns whether anything changed.
    pub fn set_label(&mut self, protocol: Protocol, port: u16, label: Option<&str>) -> bool {
        let key = port_key(protocol, port);
        match label.map(str::trim).filter(|l| !l.is_empty()) {
            Some(l) => self.labels.insert(key, l.to_string()).as_deref() != Some(l),
            None => self.labels.remove(&key).is_some(),
        }
    }

    /// Toggle a pin. Returns the new state.
    pub fn toggle_pin(&mut self, protocol: Protocol, port: u16) -> bool {
        toggle(&mut self.pins, port_key(protocol, port))
    }

    /// Toggle user-hidden. Returns the new state.
    pub fn toggle_hidden(&mut self, protocol: Protocol, port: u16) -> bool {
        toggle(&mut self.hidden, port_key(protocol, port))
    }
}

fn toggle(set: &mut BTreeSet<String>, key: String) -> bool {
    if set.remove(&key) {
        false
    } else {
        set.insert(key);
        true
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn spotlight_defaults_off_and_cleans_folders() {
        let d = AppSettings::default();
        assert!(!d.spotlight.enabled);
        assert!(d.spotlight.chosen.is_empty());
        assert!(d.spotlight.sample);
        assert_eq!(d.spotlight.impact_range, ImpactRange::Total);
        let old: Config = serde_json::from_str(r#"{"app":{}}"#).unwrap();
        assert_eq!(old.app.spotlight, SpotlightSettings::default());
        let mut s = AppSettings::default();
        s.spotlight.chosen = vec![
            "/Users/a/p/target/".into(),
            "/Users/a/p/target".into(),
            "relative/x".into(),
            "/".into(),
            "/Users/a/../b".into(),
            "/Users/a/./b".into(),
            "/Users/a/q".into(),
        ];
        let c = s.clamped();
        // Spotlight is macOS-only: a Unix path is not absolute on Windows, and is dropped.
        if cfg!(unix) {
            assert_eq!(c.spotlight.chosen, vec!["/Users/a/p/target", "/Users/a/q"]);
        } else {
            assert!(c.spotlight.chosen.is_empty());
        }
        let cfg: Config =
            serde_json::from_str(r#"{"app":{"spotlight":{"enabled":true,"impact_range":"week"}}}"#)
                .unwrap();
        assert!(cfg.app.spotlight.enabled);
        assert!(cfg.app.spotlight.sample);
        assert_eq!(cfg.app.spotlight.impact_range, ImpactRange::Week);
    }

    #[test]
    fn language_keeps_tags_and_resets_anything_else() {
        for ok in ["system", "en", "tr", "pt-BR", "zh-CN", "zh-Hant-TW"] {
            let s = AppSettings {
                language: ok.to_owned(),
                ..AppSettings::default()
            };
            assert_eq!(s.clamped().language, ok);
        }
        for bad in [
            "",
            "e",
            "english",
            "../etc",
            "tr_TR",
            "en-",
            "x-toolongpart",
        ] {
            let s = AppSettings {
                language: bad.to_owned(),
                ..AppSettings::default()
            };
            assert_eq!(s.clamped().language, SYSTEM_LANGUAGE, "{bad}");
        }
    }
    use super::*;

    #[test]
    fn limits_layout_defaults_to_empty_and_round_trips() {
        let old: AppSettings = serde_json::from_str("{}").expect("parse");
        assert!(
            old.limits_order.is_empty() && old.limits_hidden.is_empty(),
            "expected nothing"
        );
        let app = AppSettings {
            limits_order: vec!["cursor".into(), "codex".into()],
            limits_hidden: vec!["gemini-cli".into()],
            ..AppSettings::default()
        };
        let back: AppSettings =
            serde_json::from_str(&serde_json::to_string(&app).expect("ser")).expect("de");
        assert_eq!(back.limits_order, app.limits_order);
        assert_eq!(back.limits_hidden, app.limits_hidden);
    }

    #[test]
    fn missing_file_yields_defaults() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cfg = Config::load_from(&dir.path().join("nope.json")).expect("load");
        assert_eq!(cfg, Config::default());
        assert_eq!(cfg.app.shortcut.as_deref(), Some(DEFAULT_SHORTCUT));
    }

    #[test]
    fn corrupt_file_is_an_error_not_a_reset() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.json");
        fs::write(&path, b"{ not json").expect("write");
        assert!(matches!(Config::load_from(&path), Err(Error::Config(_))));
    }

    #[test]
    fn round_trip_and_partial_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nested").join("config.json");
        let mut cfg = Config::default();
        assert!(cfg.set_label(Protocol::Tcp, 3000, Some("  Blog  ")));
        assert!(!cfg.set_label(Protocol::Tcp, 3000, Some("Blog")));
        assert!(cfg.toggle_pin(Protocol::Tcp, 3000));
        assert!(cfg.toggle_hidden(Protocol::Udp, 5353));
        cfg.protected.push("my-daemon".into());
        cfg.save_to(&path).expect("save");

        let back = Config::load_from(&path).expect("load");
        assert_eq!(back, cfg);
        assert_eq!(back.label(Protocol::Tcp, 3000), Some("Blog"));
        assert!(back.is_pinned(Protocol::Tcp, 3000));
        assert!(back.is_hidden(Protocol::Udp, 5353));
        assert!(!path.with_extension("json.tmp").exists());

        // Old or hand-edited files with missing keys still load.
        fs::write(&path, br#"{"labels":{"tcp:80":"nginx"}}"#).expect("write");
        let partial = Config::load_from(&path).expect("load partial");
        assert_eq!(partial.label(Protocol::Tcp, 80), Some("nginx"));
        assert!(!partial.app.notify_new_ports);
        assert!(partial.app.tray_attention);
        assert!(partial.app.colored_agent_icons);
    }

    #[test]
    fn menu_bar_falls_back_to_the_count_and_skips_unknown_slots() {
        let mark = MenuSlot::new(MenuModule::Mark, SlotStyle::Text);
        let mut app = AppSettings::default();
        assert_eq!(
            app.menu_bar(),
            [mark, MenuSlot::new(MenuModule::Ports, SlotStyle::Text)]
        );
        app.tray_count = TrayCount::Off;
        assert_eq!(app.menu_bar(), [mark]);
        app.menu_bar = Some(Vec::new());
        assert_eq!(app.menu_bar(), [mark], "never blank");

        let json = r#"{"app":{"menu_bar":[
            {"module":"claude_limit","style":"bars"},
            {"module":"cpu","style":"ring"},
            {"module":"agents"},
            {"module":"agents","style":"text"}]}}"#;
        let cfg: Config = serde_json::from_str(json).expect("parse");
        assert_eq!(
            cfg.app.menu_bar(),
            [
                MenuSlot::new(MenuModule::ClaudeLimit, SlotStyle::Bars),
                MenuSlot::new(MenuModule::Agents, SlotStyle::Stacked),
            ]
        );
        let back: Config =
            serde_json::from_str(&serde_json::to_string(&cfg).expect("json")).expect("parse");
        assert_eq!(back, cfg);
    }

    #[test]
    fn the_disk_module_round_trips_and_is_in_no_default_set() {
        let json = r#"{"app":{"menu_bar":[{"module":"disk","style":"text"}]}}"#;
        let cfg: Config = serde_json::from_str(json).expect("parse");
        assert_eq!(
            cfg.app.menu_bar(),
            [MenuSlot::new(MenuModule::Disk, SlotStyle::Text)]
        );
        let back: Config =
            serde_json::from_str(&serde_json::to_string(&cfg).expect("json")).expect("parse");
        assert_eq!(back, cfg);
        let default = AppSettings::default().menu_bar();
        assert!(default.iter().all(|s| s.module != MenuModule::Disk));
    }

    #[test]
    fn settings_enums_use_lowercase_names_and_unknown_keys_default() {
        let json = r#"{"app":{"theme":"dark","accent":"teal","assistant":"chatgpt",
            "search_engine":"duckduckgo","tray_count":"dev","window_width":9000,
            "panel_opacity":10}}"#;
        let cfg: Config = serde_json::from_str(json).expect("parse");
        assert_eq!(cfg.app.theme, Theme::Dark);
        assert_eq!(cfg.app.accent, Accent::Teal);
        assert_eq!(cfg.app.assistant, Assistant::ChatGpt);
        assert_eq!(cfg.app.search_engine, SearchEngine::DuckDuckGo);
        assert_eq!(cfg.app.tray_count, TrayCount::Dev);
        assert_eq!(cfg.app.text_size, TextSize::Medium);
        let app = cfg.app.clamped();
        assert_eq!(app.window_width, *WINDOW_WIDTH_RANGE.end());
        assert_eq!(app.panel_opacity, *PANEL_OPACITY_RANGE.start());
        assert_eq!(app.window_height, DEFAULT_WINDOW_HEIGHT);

        let text = serde_json::to_string(&AppSettings::default()).expect("serialise");
        assert!(text.contains(r#""theme":"system""#));
        assert!(text.contains(r#""search_engine":"duckduckgo""#));
    }

    #[test]
    fn reclaim_scan_defaults_to_daily_and_old_configs_load() {
        assert_eq!(AppSettings::default().reclaim_scan, ReclaimScan::Daily);
        let old: Config = serde_json::from_str(r#"{"app":{"auto_clean":"weekly"}}"#).unwrap();
        assert_eq!(old.app.reclaim_scan, ReclaimScan::Daily);
        let cfg: Config =
            serde_json::from_str(r#"{"app":{"reclaim_scan":"every_6_hours"}}"#).unwrap();
        assert_eq!(cfg.app.reclaim_scan, ReclaimScan::Every6Hours);
        let text = serde_json::to_string(&Config::default()).unwrap();
        assert!(text.contains(r#""reclaim_scan":"daily""#));
    }

    #[test]
    fn prices_are_off_by_default_and_old_configs_load() {
        assert!(!AppSettings::default().prices_enabled);
        let old: Config = serde_json::from_str(r#"{"app":{"codex_resets":true}}"#).unwrap();
        assert!(!old.app.prices_enabled);
        let on: Config = serde_json::from_str(r#"{"app":{"prices_enabled":true}}"#).unwrap();
        assert!(on.app.prices_enabled);
    }

    #[test]
    fn update_check_is_on_by_default_and_kept_when_off() {
        assert!(AppSettings::default().update_check);
        let old: Config = serde_json::from_str(r#"{"app":{}}"#).unwrap();
        assert!(old.app.update_check);
        let off: Config = serde_json::from_str(r#"{"app":{"update_check":false}}"#).unwrap();
        assert!(!off.app.update_check);
    }

    #[test]
    fn auto_clean_is_off_by_default_and_low_space_is_clamped() {
        let app = AppSettings::default();
        assert_eq!(app.auto_clean, AutoClean::Off);
        assert!(
            app.auto_clean_targets.is_empty(),
            "{:?}",
            app.auto_clean_targets
        );
        let cfg: Config = serde_json::from_str(
            r#"{"app":{"auto_clean":"low_space","auto_clean_targets":["npm"],"low_space_gb":0}}"#,
        )
        .unwrap();
        assert_eq!(cfg.app.auto_clean, AutoClean::LowSpace);
        assert_eq!(cfg.app.auto_clean_targets, ["npm"]);
        for (text, mode) in [("daily", AutoClean::Daily), ("monthly", AutoClean::Monthly)] {
            let cfg: Config =
                serde_json::from_str(&format!(r#"{{"app":{{"auto_clean":"{text}"}}}}"#)).unwrap();
            assert_eq!(cfg.app.auto_clean, mode);
            let back = serde_json::to_string(&cfg).unwrap();
            assert!(back.contains(&format!(r#""auto_clean":"{text}""#)));
        }
        assert_eq!(cfg.app.clamped().low_space_gb, 1);
        let text = serde_json::to_string(&Config::default()).unwrap();
        assert!(text.contains(r#""auto_clean":"off""#));
    }

    #[test]
    fn reclaim_notices_are_off_by_default_and_their_sizes_clamped() {
        let app = AppSettings::default();
        assert!(!app.notify_low_space && !app.notify_reclaim_worth && !app.notify_reclaim_growth);
        assert_eq!(app.reclaim_worth_gb, DEFAULT_RECLAIM_WORTH_GB);
        assert_eq!(app.reclaim_growth_gb, DEFAULT_RECLAIM_GROWTH_GB);
        // A file from before these fields keeps its own low-space choice.
        let old: Config =
            serde_json::from_str(r#"{"app":{"notify_low_space":true,"low_space_gb":20}}"#).unwrap();
        assert!(old.app.notify_low_space);
        assert!(!old.app.notify_reclaim_worth);
        let wild: Config =
            serde_json::from_str(r#"{"app":{"reclaim_worth_gb":0,"reclaim_growth_gb":5000}}"#)
                .unwrap();
        let app = wild.app.clamped();
        assert_eq!(app.reclaim_worth_gb, 1);
        assert_eq!(app.reclaim_growth_gb, 1000);
    }

    #[test]
    fn reclaim_folders_default_to_agent_folders_only() {
        let app = AppSettings::default();
        assert!(app.reclaim_agent_folders);
        assert!(app.reclaim_roots.is_empty(), "{:?}", app.reclaim_roots);
        assert!(!app.reclaim_downloads);
        let cfg: Config = serde_json::from_str(
            r#"{"app":{"reclaim_agent_folders":false,"reclaim_roots":["~/code"],"reclaim_downloads":true}}"#,
        )
        .unwrap();
        assert!(!cfg.app.reclaim_agent_folders);
        assert_eq!(cfg.app.reclaim_roots, ["~/code"]);
        assert!(cfg.app.reclaim_downloads);
    }

    #[test]
    fn popover_now_is_on_by_default_and_its_layout_round_trips() {
        let app = AppSettings::default();
        assert!(app.popover_now);
        assert!(app.popover_pace);
        assert_eq!(app.popover_limit_windows, LimitWindows::Closest);
        assert_eq!(app.popover_limit_style, LimitStyle::Bar);
        let cfg: Config = serde_json::from_str(
            r#"{"app":{"popover_sections":["disk","agents"],"popover_sections_collapsed":["tokens"],"popover_limit_windows":"all","popover_limit_style":"ring","popover_pace":false}}"#,
        )
        .expect("parse");
        assert_eq!(cfg.app.popover_sections, ["disk", "agents"]);
        assert_eq!(cfg.app.popover_sections_collapsed, ["tokens"]);
        assert_eq!(cfg.app.popover_limit_windows, LimitWindows::All);
        assert_eq!(cfg.app.popover_limit_style, LimitStyle::Ring);
        assert!(!cfg.app.popover_pace);
        // A file written before these settings existed reads with the defaults.
        let old: Config = serde_json::from_str(r#"{"app":{"theme":"dark"}}"#).expect("parse");
        assert!(old.app.popover_now);
        assert!(
            old.app.popover_sections.is_empty(),
            "{:?}",
            old.app.popover_sections
        );
    }

    #[test]
    fn hygiene_scan_is_off_by_default_and_round_trips() {
        let app = AppSettings::default();
        assert_eq!(app.hygiene_scan, HygieneScan::Off);
        assert_eq!(app.hygiene_scan.seconds(), None);
        assert!(app.notify_hygiene);
        let cfg: Config =
            serde_json::from_str(r#"{"app":{"hygiene_scan":"six_hours","notify_hygiene":false}}"#)
                .expect("parse");
        assert_eq!(cfg.app.hygiene_scan, HygieneScan::SixHours);
        assert_eq!(cfg.app.hygiene_scan.seconds(), Some(6 * 3600));
        assert!(!cfg.app.notify_hygiene);
        assert_eq!(HygieneScan::Weekly.seconds(), Some(7 * 24 * 3600));
        let text = serde_json::to_string(&AppSettings::default()).expect("serialise");
        assert!(text.contains(r#""hygiene_scan":"off""#));
    }

    #[test]
    fn loading_clamps_out_of_range_sizes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.json");
        fs::write(
            &path,
            br#"{"app":{"window_width":10,"window_height":5000}}"#,
        )
        .expect("write");
        let cfg = Config::load_from(&path).expect("load");
        assert_eq!(cfg.app.window_width, *WINDOW_WIDTH_RANGE.start());
        assert_eq!(cfg.app.window_height, *WINDOW_HEIGHT_RANGE.end());
    }

    #[test]
    fn the_old_ring_icon_reads_as_the_mark() {
        let cfg: Config = serde_json::from_str(r#"{"app":{"tray_icon":"ring"}}"#).expect("parse");
        assert_eq!(cfg.app.tray_icon, TrayIcon::Mark);
        let json = serde_json::to_string(&TrayIcon::Mark).expect("serialise");
        assert_eq!(json, r#""mark""#);
    }

    #[test]
    fn clearing_a_label_removes_it() {
        let mut cfg = Config::default();
        cfg.set_label(Protocol::Tcp, 1, Some("x"));
        assert!(cfg.set_label(Protocol::Tcp, 1, Some("   ")));
        assert!(cfg.labels.is_empty(), "{:?}", cfg.labels);
        assert!(!cfg.set_label(Protocol::Tcp, 1, None));
    }

    #[test]
    fn toggles_flip() {
        let mut cfg = Config::default();
        assert!(cfg.toggle_pin(Protocol::Tcp, 1));
        assert!(!cfg.toggle_pin(Protocol::Tcp, 1));
        assert!(!cfg.is_pinned(Protocol::Tcp, 1));
    }

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn config_dir_override() {
        let _guard = ENV_LOCK.lock().unwrap();
        // Only checks the override branch; the platform branches need a real HOME.
        std::env::set_var("YARDMASTER_CONFIG_DIR", "/tmp/yardmaster-test-cfg");
        assert_eq!(
            config_path(),
            Some(PathBuf::from("/tmp/yardmaster-test-cfg/config.json"))
        );
        std::env::remove_var("YARDMASTER_CONFIG_DIR");
    }

    #[test]
    fn empty_config_dir_env_is_ignored() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::remove_var("YARDMASTER_CONFIG_DIR");
        let default = config_path();
        std::env::set_var("YARDMASTER_CONFIG_DIR", "");
        assert_eq!(config_path(), default);
        std::env::remove_var("YARDMASTER_CONFIG_DIR");
    }

    #[test]
    fn load_and_save_prune_empty_protected_and_clamp_settings() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.json");
        fs::write(
            &path,
            br#"{"protected":["","  ","my-db","\t"],"app":{"window_width":1}}"#,
        )
        .expect("write");
        let loaded = Config::load_from(&path).expect("load");
        assert_eq!(loaded.protected, vec!["my-db".to_owned()]);
        assert_eq!(loaded.app.window_width, *WINDOW_WIDTH_RANGE.start());

        let raw = Config {
            protected: vec![String::new(), "   ".into(), "keeper".into()],
            app: AppSettings {
                window_width: 9999,
                ..AppSettings::default()
            },
            ..Config::default()
        };
        raw.save_to(&path).expect("save");
        let saved: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(saved["protected"], serde_json::json!(["keeper"]));
        assert_eq!(
            saved["app"]["window_width"],
            serde_json::json!(*WINDOW_WIDTH_RANGE.end())
        );
    }

    #[test]
    fn carries_over_the_legacy_config_once() {
        let root = std::env::temp_dir().join(format!("yardmaster-legacy-{}", std::process::id()));
        let old = root.join(LEGACY_DIR_NAME).join(FILE_NAME);
        let new = root.join(DIR_NAME).join(FILE_NAME);
        let mut legacy = Config::default();
        legacy.protected.push("my-db".into());
        legacy.save_to(&old).unwrap();

        let loaded = Config::load_or_carry_over(&new, Some(&old)).unwrap();
        assert_eq!(loaded.protected, vec!["my-db".to_owned()]);
        assert!(new.is_file() && old.is_file());

        // Once the new file exists, the legacy one is ignored.
        Config::default().save_to(&new).unwrap();
        let again = Config::load_or_carry_over(&new, Some(&old)).unwrap();
        assert!(again.protected.is_empty(), "{:?}", again.protected);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
