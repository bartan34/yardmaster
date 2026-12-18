//! Tokens for the main window's Usage view.
//!
//! The numbers come from `yardmaster_agents::usage` over the sessions of the last scan
//! (the same ones History and Reclaim show); every label is made here. Token counts
//! only; the opt-in price estimates are a separate view (`crate::pricing_view`). Plan
//! limits are each tool's last reading (Codex's newest rollout snapshot, Claude Code's
//! last relayed statusLine input), which can be old; the labels say how old and
//! whether a window has reset since. A tool that keeps no limits on disk is listed with
//! a note, never with a made-up 0 %.
//!
//! Before counting, the sessions go through the usage ledger ([`recorded`]): the app is
//! its only writer, so totals keep sessions whose transcripts were deleted since.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use yardmaster_agents::gemini_limits::CliSetup;
use yardmaster_agents::ledger::{is_recorded_only, Ledger, LedgerWriter};
use yardmaster_agents::usage::{local_format, usage_agent, usage_label, window_label};
use yardmaster_agents::{
    vendor_order, AgentLimits, AgentTokens, GroupUsage, LimitSource, RateLimits, RateWindow,
    ResetCredits, Session, TokenTotals, UsageOptions, UsageReport,
};
use yardmaster_core::config::{AppSettings, LimitsShow, ResetStyle};
use yardmaster_core::Agent;

use crate::claude_fetch::ClaudeFetchStatus;
use crate::vendor_fetch::{SideFetch, VendorFetchStatus};

use crate::sessions::{self, count_label, percent, project_label, tilde};

/// Projects, models, and sessions listed before the rest is left out.
const TOP: usize = 8;

/// Short month names, `01` → `Jan`.
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// What the Usage view asks for.
#[derive(Debug, Clone, Deserialize)]
pub struct UsageRequest {
    /// Local days, today included; 0 is everything on disk.
    pub days: u32,
    /// Any agent's serde name (`claude-code`, `codex`, `gemini-cli`, `qwen-code`, …); all agents when absent.
    pub agent: Option<Agent>,
}

/// Everything the Usage view shows.
#[derive(Debug, Clone, Serialize)]
pub struct UsagePayload {
    /// `164.4M`.
    pub total: String,
    /// `tokens in 14 sessions · 27 Sep – 3 Oct`.
    pub summary: String,
    /// Input, output, cache reads, cache writes.
    pub split: Vec<Stat>,
    /// `Per day` or `Per month`; empty when there is nothing to chart (today only).
    pub chart_title: String,
    /// Oldest first.
    pub bars: Vec<Bar>,
    /// The period's agents in vendor order, with their totals: the legend of the
    /// per-agent split.
    pub chart_agents: Vec<Part>,
    /// Input + output, then cache: the legend of the per-kind split.
    pub chart_kinds: Vec<Part>,
    /// Largest first.
    pub agents: Vec<Share>,
    /// Largest first, at most a few.
    pub projects: Vec<Share>,
    /// Largest first, at most a few.
    pub models: Vec<Share>,
    /// Per model provider, largest first, at most a few.
    pub providers: Vec<Share>,
    /// Largest first, at most a few.
    pub sessions: Vec<Share>,
    /// Plan limits per tool: Claude Code and Codex first, then every other agent with
    /// sessions on disk (with a note instead of windows); only the agent asked for.
    pub limits: Vec<Limits>,
    /// One line per agent used in the period that keeps no token counts on disk:
    /// `Not counted: 12 Cursor sessions (Cursor keeps no token counts on disk)`.
    pub untracked: Vec<String>,
}

/// One number with a name.
#[derive(Debug, Clone, Serialize)]
pub struct Stat {
    /// `Cache reads`.
    pub label: String,
    /// `157.0M`.
    pub value: String,
    /// What the number means.
    pub title: String,
}

/// One day or month of the chart.
#[derive(Debug, Clone, Serialize)]
pub struct Bar {
    /// `Sat`, `Sep`.
    pub label: String,
    /// `3 Oct`, `2026`.
    pub sub: String,
    /// `64.0M`; empty for no use.
    pub value: String,
    /// Height relative to the largest bar, 0–100.
    pub percent: u8,
    /// `Sat 3 Oct · 64.0M tokens in 1 session`.
    pub title: String,
    /// The bar for today or this month.
    pub current: bool,
    /// The same tokens per agent, in the order of `chart_agents` (agents without use
    /// that day left out).
    pub agents: Vec<Part>,
    /// The same tokens as input + output, then cache.
    pub kinds: Vec<Part>,
}

/// One part of a bar or row: one agent's tokens, or one kind of token.
#[derive(Debug, Clone, Serialize)]
pub struct Part {
    /// Stable key: the agent's label, or `fresh` / `cache`.
    pub key: String,
    /// `Claude Code`, `Input + output`, `Cache`.
    pub label: String,
    /// The agent of an agent part (it picks the colour); none for a kind.
    pub agent: Option<Agent>,
    /// The count; the UI scales parts against each other.
    pub tokens: u64,
    /// `12.4M`.
    pub value: String,
}

/// One agent, project, model, or session and its share of the period.
#[derive(Debug, Clone, Serialize)]
pub struct Share {
    /// Stable React key.
    pub key: String,
    /// `yardmaster`, `claude-opus-5`, a session title.
    pub label: String,
    /// Folder, agent, or project, for a second line.
    pub detail: Option<String>,
    /// `64.0M`.
    pub value: String,
    /// `9 sessions`, or the agent for a session row.
    pub note: String,
    /// Share of the period's total, 0–100.
    pub percent: u8,
    /// The agent of an agent or session row, for its colour dot.
    pub agent: Option<Agent>,
    /// The same tokens per agent, in vendor order, for a stacked bar.
    pub parts: Vec<Part>,
}

/// One tool's last reported plan limits.
#[derive(Debug, Clone, Serialize)]
pub struct Limits {
    /// Whose limits.
    pub agent: Agent,
    /// `Codex · Plus plan`, `Claude Code`.
    pub title: String,
    /// `As of Tue 22 Sep 17:53`; empty without a reading.
    pub as_of: String,
    /// When the reading was taken, milliseconds since the Unix epoch, for an
    /// "Updated 2m ago" that keeps counting; `None` without a reading.
    pub at_ms: Option<u64>,
    /// A hint when the reading is older than a day: tools only report while used.
    pub stale: Option<String>,
    /// Shortest window first; empty without a reading.
    pub windows: Vec<Meter>,
    /// Window keys nearest their limit first (most used; a window that reset since
    /// the reading last), hidden ones included: a one-line summary or an agent card
    /// shows the first key still in `windows`.
    pub closest: Vec<String>,
    /// Why there is no reading: `Keeps no limit data on disk`, or how to get one.
    pub missing: Option<String>,
    /// Where Claude Code's reading came from: `OAuth`, `CLI`, `Web`, `Status line`.
    pub source: Option<String>,
    /// A note on what the source leaves out (the CLI screen has no plan name).
    pub detail: Option<String>,
    /// Claude Code only: what the limits worker last did and can use.
    pub fetch: Option<ClaudeFetchStatus>,
    /// When the tool was last used, milliseconds since the Unix epoch: now while a
    /// session runs, else the reading's time for a tool that reports only while used
    /// (Codex). `None` when unknown (Claude Code's reading is fetched, not a use).
    pub last_used_ms: Option<u64>,
    /// Not used for [`COLLAPSE_AFTER_DAYS`] days (and not running): the popover shows
    /// one line instead of the meters.
    pub collapsed: bool,
    /// Free limit resets on hand: `2 free resets · expire Thu 20 Nov`.
    pub resets: Option<String>,
    /// Cursor, and Codex when its reset credits are on: what that optional fetch last
    /// did (Settings → Limits).
    pub side: Option<SideFetch>,
    /// Windows the user hid (Settings `limits_windows_hidden`), in arranged order: the
    /// card lists them on one quiet line so each can be shown again.
    pub hidden_windows: Vec<HiddenWindow>,
    /// Gemini only: set while its source is on, the Gemini app is closed, and `agy`
    /// cannot read the quota until the user connects it; the card then shows a short
    /// "Connect CLI" guide instead of an error.
    pub gemini_setup: Option<GeminiSetup>,
}

/// What the Gemini card needs to offer the Connect CLI steps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GeminiSetup {
    /// What is missing: agy itself, or its sign-in.
    pub reason: CliSetup,
    /// The command to run in Terminal (the agy path, shell-quoted when needed);
    /// `None` when agy was not found.
    pub command: Option<String>,
}

/// A window the user hid, kept so the card can offer to show it again.
#[derive(Debug, Clone, Serialize)]
pub struct HiddenWindow {
    /// The window's [`window_key`].
    pub key: String,
    /// The label its bar would have had: `Weekly · Fable`.
    pub label: String,
}

/// A tool unused this long collapses to one line in the Limits tab.
pub const COLLAPSE_AFTER_DAYS: u64 = 7;

/// How the settings ask limits to read (Settings → Limits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Display {
    /// Show what is left rather than what is used.
    pub left: bool,
    /// Reset times as a clock time rather than a countdown.
    pub clock: bool,
    /// Add a pace line under each window.
    pub pace: bool,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            left: false,
            clock: false,
            pace: true,
        }
    }
}

impl Display {
    /// The display the app settings ask for.
    #[must_use]
    pub fn of(app: &AppSettings) -> Self {
        Self {
            left: app.limits_show == LimitsShow::Left,
            clock: app.reset_style == ResetStyle::Clock,
            pace: app.show_pace,
        }
    }
}

/// One rate-limit window.
#[derive(Debug, Clone, Serialize)]
pub struct Meter {
    /// Stable id inside the card, see [`window_key`]: `300`, `10080:Fable`.
    pub key: String,
    /// `5-hour`, `Weekly`.
    pub label: String,
    /// A shorter name for a line of text: `5 h window`, `Weekly window`,
    /// `Weekly · Fable` (a scoped window keeps its label).
    pub short: String,
    /// `43% used`, or `57% left` when the settings show what is left.
    pub used: String,
    /// Percent used, as reported: past 100 when a plan reads over its limit (the level
    /// follows it; only `fill` stops at 100).
    pub percent: u16,
    /// How full to draw the bar or ring, 0–100: used, or left, as `used` reads.
    pub fill: u8,
    /// `Resets in 2h 13m` or `Resets 16:00` / `Resets Thu 22 Oct`, as the settings ask;
    /// once past, `Reset at 16:00` / `Reset Thu 22 Oct`.
    pub reset: String,
    /// The reset as a clock time whatever the settings: `16:00` within a day,
    /// `Mon 09:00` within a week, `22 Oct` beyond; none without a reset time or once
    /// past.
    pub reset_clock: Option<String>,
    /// When the window resets, milliseconds since the Unix epoch.
    pub resets_at_ms: Option<u64>,
    /// How use compares with an even spread over the window, when worth saying.
    pub pace: Option<Pace>,
    /// True when the window has reset since the snapshot; `used` is then 0 %.
    pub reset_since: bool,
    /// How close to the limit, for the colour of the ring or bar.
    pub level: Level,
    /// `Near limit`, `At limit`, or `Over limit` (past 100 %), so the level never rests
    /// on colour alone.
    pub level_label: Option<String>,
}

/// Use against an even spread over the window: `12% in deficit · Runs out in 1h 20m`.
/// The idea (expected use from elapsed time, a projected run-out) follows CodexBar's
/// usage pace (MIT, steipete/CodexBar), adapted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pace {
    /// `On pace`, `12% in deficit`, `8% in reserve`.
    pub label: String,
    /// `Lasts until reset`, `Runs out in 1h 20m`.
    pub detail: String,
    /// True when use runs ahead of the even spread.
    pub deficit: bool,
    /// Where an even spread would be now, 0–100, in the bar's own terms (used, or left
    /// when the settings show what is left): the tick a bar or ring draws for pace.
    pub marker: u8,
}

/// A limit window's level: under 75 %, 75–89 %, 90 % and up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Under 75 %.
    Ok,
    /// 75–89 %.
    Near,
    /// 90 % and up.
    Over,
}

impl Level {
    /// The level of a used percentage (past 100 is still [`Self::Over`]).
    #[must_use]
    pub fn of(percent: u16) -> Self {
        match percent {
            0..=74 => Self::Ok,
            75..=89 => Self::Near,
            _ => Self::Over,
        }
    }

    /// The words for this level at `percent` used: past 100 reads "Over limit".
    fn label(self, percent: u16) -> Option<String> {
        match self {
            Self::Ok => None,
            Self::Near => Some("Near limit".to_owned()),
            Self::Over if percent > 100 => Some("Over limit".to_owned()),
            Self::Over => Some("At limit".to_owned()),
        }
    }
}

/// The app's usage ledger, loaded on first use; one record-and-save at a time.
static LEDGER: Mutex<Option<LedgerWriter>> = Mutex::new(None);

/// `sessions` recorded into the usage ledger (`data_dir()/usage/ledger.json`, saved
/// only when a count grew) and merged with it, for usage only: sessions on disk keep
/// the larger counts, and sessions whose transcripts are gone come back as
/// path-less entries. Call it off the UI thread. Without a data folder, `sessions`.
#[must_use]
pub fn recorded(sessions: &[Session], now_ms: u64) -> Vec<Session> {
    let Some(dir) = yardmaster_core::config::data_dir() else {
        return sessions.to_vec();
    };
    let mut guard = LEDGER.lock().unwrap_or_else(PoisonError::into_inner);
    let writer = guard.get_or_insert_with(|| LedgerWriter::open(Ledger::path(&dir)));
    if let Err(e) = writer.record(sessions, now_ms) {
        eprintln!("yardmaster: usage ledger not saved: {e}");
    }
    // Cursor's tokens come from cursor.com, after the ledger: they are Yardmaster's own
    // record already and never a transcript that could be deleted.
    yardmaster_agents::cursor_usage::with_account(writer.ledger().apply(sessions.to_vec()), &dir)
}

/// The options for `yardmaster_agents::usage`.
#[must_use]
pub fn options(request: &UsageRequest) -> UsageOptions {
    UsageOptions {
        days: request.days,
        agent: request.agent.clone(),
        project: None,
    }
}

/// Labels for a report over `sessions` (the slice it was computed from). `stored` are
/// the readings kept under `data_dir()/limits` (Claude Code, Cursor, Gemini); Codex's
/// comes with the report.
#[must_use]
pub fn payload(
    report: &UsageReport,
    sessions: &[Session],
    request: &UsageRequest,
    now_ms: u64,
    home: Option<&Path>,
    stored: &[AgentLimits],
    display: Display,
) -> UsagePayload {
    let days = request.days;
    let total = report.total.total();
    let t = &report.total;
    let stat = |label: &str, value: u64, title: &str| Stat {
        label: label.to_owned(),
        value: count_label(value),
        title: title.to_owned(),
    };
    let range = match (report.from.as_deref(), days) {
        (_, 1) => "today".to_owned(),
        (Some(from), _) if from != report.to => {
            format!("{} – {}", short_date(from), short_date(&report.to))
        }
        _ => short_date(&report.to),
    };
    let summary = if report.session_count == 0 {
        format!("tokens · {range}")
    } else {
        format!(
            "tokens in {} {} · {range}",
            report.session_count,
            if report.session_count == 1 {
                "session"
            } else {
                "sessions"
            }
        )
    };
    let (chart_title, bars) = match days {
        1 => (String::new(), Vec::new()),
        0 => ("Per month".to_owned(), month_bars(report)),
        _ => ("Per day".to_owned(), day_bars(report)),
    };
    let mut chart_agents: Vec<AgentTokens> = report
        .agents
        .iter()
        .flat_map(|g| g.agents.iter().cloned())
        .collect();
    chart_agents.sort_by(|a, b| vendor_order(&a.agent, &b.agent));
    UsagePayload {
        total: count_label(total),
        summary,
        split: vec![
            stat("Input", t.input, "Uncached input tokens"),
            stat("Output", t.output, "Output tokens, reasoning included"),
            stat(
                "Cache reads",
                t.cache_read,
                "Input tokens served from the prompt cache",
            ),
            stat(
                "Cache writes",
                t.cache_write,
                "Input tokens written to the prompt cache",
            ),
        ],
        chart_title,
        bars,
        chart_agents: agent_parts(&chart_agents),
        chart_kinds: kind_parts(t),
        agents: shares(&report.agents, total, usize::MAX, |g| (g.key.clone(), None)),
        projects: shares(&report.projects, total, TOP, |g| {
            if g.key.is_empty() {
                (project_label(None), None)
            } else {
                let path = Path::new(&g.key);
                (project_label(Some(path)), Some(tilde(path, home)))
            }
        }),
        models: shares(&report.models, total, TOP, |g| {
            if g.key.is_empty() {
                ("Model not recorded".to_owned(), None)
            } else {
                (g.key.clone(), None)
            }
        }),
        providers: shares(&report.providers, total, TOP, |g| {
            if g.key.is_empty() {
                ("Provider not known".to_owned(), None)
            } else {
                (g.key.clone(), None)
            }
        }),
        sessions: session_shares(report, sessions, total),
        limits: all_limits(
            sessions,
            request.agent.as_ref(),
            stored,
            report.rate_limits.as_ref(),
            now_ms,
            display,
        ),
        untracked: report.untracked.iter().map(untracked_line).collect(),
    }
}

/// `Not counted: 12 Cursor sessions (Cursor keeps no token counts on disk)`.
pub(crate) fn untracked_line(u: &yardmaster_agents::UntrackedAgent) -> String {
    let noun = if u.sessions == 1 {
        "session"
    } else {
        "sessions"
    };
    let why = if u.agent == Agent::Cursor {
        "Cursor keeps no token counts on disk; turn on Cursor in Settings → Limits to read them from cursor.com".to_owned()
    } else {
        format!("{} keeps no token counts on disk", u.label)
    };
    format!("Not counted: {} {} {noun} ({why})", u.sessions, u.label)
}

/// The largest sessions, titled from `sessions` (the slice the report indexes).
fn session_shares(report: &UsageReport, sessions: &[Session], total: u64) -> Vec<Share> {
    report
        .sessions
        .iter()
        .take(TOP)
        .map(|u| {
            let s = sessions.get(u.index);
            let title = match s {
                Some(s) if yardmaster_agents::cursor_usage::is_account(s) => {
                    "Cursor account (cursor.com)".to_owned()
                }
                Some(s) if is_recorded_only(s) => "Transcript deleted".to_owned(),
                _ => s
                    .and_then(|s| s.title.as_deref().or(s.first_prompt.as_deref()))
                    .map(yardmaster_core::redact::strip_control)
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| "Untitled".to_owned()),
            };
            Share {
                key: s.map_or_else(|| u.id.clone(), sessions::key),
                label: title,
                detail: Some(project_label(u.cwd.as_deref())),
                value: count_label(u.tokens.total()),
                note: u.agent.label(),
                percent: percent(u.tokens.total(), total),
                agent: Some(u.agent.clone()),
                parts: agent_parts(&[AgentTokens {
                    agent: u.agent.clone(),
                    tokens: u.tokens,
                }]),
            }
        })
        .collect()
}

/// Claude Code and Codex (with a reading, or with sessions), then every other agent
/// that has sessions (Gemini CLI and Antigravity as one Gemini), each with its reading
/// or a note; only `only` when given.
pub(crate) fn all_limits(
    sessions: &[Session],
    only: Option<&Agent>,
    stored: &[AgentLimits],
    codex: Option<&RateLimits>,
    now_ms: u64,
    display: Display,
) -> Vec<Limits> {
    // Limits follow the tools on disk, not sessions known only from the ledger.
    let sessions: Vec<&Session> = sessions.iter().filter(|s| !is_recorded_only(s)).collect();
    let mut agents: Vec<Agent> = vec![Agent::ClaudeCode, Agent::Codex];
    for s in &sessions {
        let agent = usage_agent(&s.agent);
        if !agents.contains(&agent) {
            agents.push(agent);
        }
    }
    let only = only.map(usage_agent);
    agents
        .into_iter()
        .filter(|a| only.as_ref().is_none_or(|o| o == a))
        .filter_map(|agent| {
            let reading = match agent {
                Agent::Codex => codex,
                _ => stored.iter().find(|r| r.agent == agent).map(|r| &r.limits),
            };
            if let Some(r) = reading {
                return Some(limits(&agent, r, now_ms, display));
            }
            if !sessions.iter().any(|s| usage_agent(&s.agent) == agent) {
                return None;
            }
            Some(without_reading(agent))
        })
        .collect()
}

/// The popover's Limits tab and the tray menu: Claude Code and Codex always (their
/// reading, or why there is none), then every other agent running now, in vendor order.
#[must_use]
pub fn live_limits(
    readings: &[AgentLimits],
    running: &[Agent],
    now_ms: u64,
    display: Display,
    claude: Option<&ClaudeFetchStatus>,
    vendor: Option<&VendorFetchStatus>,
) -> Vec<Limits> {
    let mut agents: Vec<Agent> = vec![Agent::ClaudeCode, Agent::Codex];
    // Cursor once it can have a reading: one stored, its source on, or the app here.
    let cursor_known = readings.iter().any(|r| r.agent == Agent::Cursor)
        || vendor.is_some_and(|v| v.cursor.enabled || v.cursor_app_found);
    if cursor_known {
        agents.push(Agent::Cursor);
    }
    // Gemini (the CLI and the Gemini app's Antigravity agent share one quota, listed
    // under Gemini CLI) once it can have a reading: one stored, a source on, or the
    // Gemini app here.
    let gemini_known = readings.iter().any(|r| r.agent == Agent::GeminiCli)
        || vendor.is_some_and(|v| {
            v.gemini_local.enabled
                || v.gemini_web.enabled
                || v.gemini_cli.enabled
                || v.gemini_app_found
        });
    if gemini_known {
        agents.push(Agent::GeminiCli);
    }
    let running: Vec<Agent> = running.iter().map(usage_agent).collect();
    let mut others: Vec<Agent> = running
        .iter()
        .filter(|a| !agents.contains(a))
        .cloned()
        .collect();
    others.sort_by(vendor_order);
    others.dedup();
    agents.extend(others);
    let mut rows: Vec<Limits> = agents
        .into_iter()
        .map(|agent| {
            let is_running = running.contains(&agent);
            let mut l = match readings.iter().find(|r| r.agent == agent) {
                Some(r) => limits(&agent, &r.limits, now_ms, display),
                None => without_reading(agent),
            };
            match l.agent {
                Agent::ClaudeCode => {
                    if let Some(status) = claude {
                        if l.windows.is_empty() {
                            l.missing = if status.setup.is_some() && !status.refreshing {
                                None
                            } else {
                                Some(claude_missing(status).to_owned())
                            };
                        }
                        l.fetch = Some(status.clone());
                    }
                }
                Agent::Cursor => {
                    if let Some(v) = vendor {
                        if l.windows.is_empty() {
                            l.missing = Some(cursor_missing(&v.cursor));
                        }
                        l.side = Some(v.cursor.clone());
                    }
                }
                Agent::Codex => {
                    l.side = vendor.map(|v| v.codex_resets.clone()).filter(|s| s.enabled);
                }
                Agent::GeminiCli => {
                    if let Some(v) = vendor {
                        let reading_ms = readings
                            .iter()
                            .find(|r| r.agent == Agent::GeminiCli)
                            .map(|r| r.limits.at_ms);
                        let side = gemini_side(v, reading_ms);
                        if l.windows.is_empty() {
                            l.missing = Some(gemini_missing(v, &side));
                        }
                        l.side = Some(side);
                        l.gemini_setup = gemini_setup(v);
                    }
                }
                _ => {}
            }
            mark_use(&mut l, is_running, now_ms);
            l
        })
        .collect();
    // Recently used first (unknown, i.e. Claude Code, ahead of them), collapsed last;
    // the sort is stable, so ties keep the vendor order above.
    rows.sort_by_key(|l| {
        (
            l.collapsed,
            std::cmp::Reverse(l.last_used_ms.unwrap_or(u64::MAX)),
        )
    });
    rows
}

/// The id the settings use for a tool in `limits_order` / `limits_hidden`: the same
/// string the UI carries (`claude-code`, `codex`, or the name of an unknown agent).
#[must_use]
pub fn limits_key(agent: &Agent) -> String {
    match serde_json::to_value(agent) {
        Ok(serde_json::Value::String(s)) => s,
        _ => agent.label(),
    }
}

/// Put `rows` in the user's order: the tools in `order` first, in that sequence, then
/// the rest in the order they came in. Ids in `order` that match no row are ignored,
/// and a repeated id counts once.
#[must_use]
pub fn order_limits(mut rows: Vec<Limits>, order: &[String]) -> Vec<Limits> {
    // Stable: unlisted rows share one rank and keep their default order.
    rows.sort_by_key(|l| {
        let key = limits_key(&l.agent);
        order.iter().position(|k| *k == key).unwrap_or(usize::MAX)
    });
    rows
}

/// The id of a window inside its tool's card, used in `limits_windows_order` and
/// `limits_windows_hidden` as `<tool id>/<key>`: the window length in minutes (`usage`
/// when none is reported), then `:<scope>` for a scoped window. `300`, `10080:Fable`,
/// `usage:Gemini app`.
#[must_use]
pub fn window_key(w: &RateWindow) -> String {
    let base = match w.window_minutes {
        Some(m) if m > 0 => m.to_string(),
        _ => "usage".to_owned(),
    };
    match &w.scope {
        Some(scope) => format!("{base}:{scope}"),
        None => base,
    }
}

/// Order each tool's windows as the user asked and move the hidden ones to
/// `hidden_windows`. Ids in `order` come first in that sequence; the rest keep their
/// default order after them. Ids that match no window are ignored, other tools are
/// untouched.
#[must_use]
pub fn arrange_windows(mut rows: Vec<Limits>, order: &[String], hidden: &[String]) -> Vec<Limits> {
    for row in &mut rows {
        let agent = limits_key(&row.agent);
        let id = |m: &Meter| format!("{agent}/{}", m.key);
        // Stable: unlisted windows share one rank and keep their default order.
        row.windows.sort_by_key(|m| {
            let id = id(m);
            order.iter().position(|k| *k == id).unwrap_or(usize::MAX)
        });
        let (gone, shown): (Vec<Meter>, Vec<Meter>) = std::mem::take(&mut row.windows)
            .into_iter()
            .partition(|m| hidden.contains(&id(m)));
        row.windows = shown;
        row.hidden_windows = gone
            .into_iter()
            .map(|m| HiddenWindow {
                key: m.key,
                label: m.label,
            })
            .collect();
    }
    rows
}

/// Drop the tools the user hid.
#[must_use]
pub fn without_hidden(mut rows: Vec<Limits>, hidden: &[String]) -> Vec<Limits> {
    rows.retain(|l| !hidden.contains(&limits_key(&l.agent)));
    rows
}

/// Why Cursor has no reading, given what its fetch last did.
fn cursor_missing(side: &SideFetch) -> String {
    if !side.enabled {
        "Cursor keeps its usage on cursor.com. Turn this on to ask it with Cursor's own sign-in."
            .to_owned()
    } else if side.refreshing {
        "Reading Cursor's usage…".to_owned()
    } else if let Some(e) = &side.error {
        e.clone()
    } else {
        "No reading yet.".to_owned()
    }
}

/// Gemini's sources as one fetch row: on when any is, refreshing while any runs, each
/// error named by its source, the latest check. The app's server and agy share one
/// switch, so both rows read the same `enabled`. `reading_ms` is when the stored
/// reading was taken; see [`gemini_errors`].
fn gemini_side(v: &VendorFetchStatus, reading_ms: Option<u64>) -> SideFetch {
    let sources = [
        ("Gemini app", &v.gemini_local),
        ("agy CLI", &v.gemini_cli),
        ("gemini.google.com", &v.gemini_web),
    ];
    let errors = gemini_errors(&sources, reading_ms);
    SideFetch {
        enabled: sources.iter().any(|(_, s)| s.enabled),
        refreshing: sources.iter().any(|(_, s)| s.refreshing),
        error: (!errors.is_empty()).then(|| errors.join(" ")),
        needs_click: false,
        checked_ms: sources.iter().filter_map(|(_, s)| s.checked_ms).max(),
    }
}

/// The errors worth showing, each named by its source. A source's error was set by
/// its last check; when the stored reading was taken after that check (another source,
/// such as agy while the Gemini app is closed, has succeeded since), the error is old
/// news and is left out, so a fresh reading never sits beside red text. An error with
/// no check time always shows.
fn gemini_errors(sources: &[(&str, &SideFetch)], reading_ms: Option<u64>) -> Vec<String> {
    sources
        .iter()
        .filter(|(_, s)| s.enabled)
        .filter(|(_, s)| match (reading_ms, s.checked_ms) {
            (Some(reading), Some(checked)) => checked >= reading,
            _ => true,
        })
        .filter_map(|(name, s)| s.error.as_ref().map(|e| format!("{name}: {e}")))
        .collect()
}

/// The Connect CLI offer: only while the source is on, the Gemini app is closed (the
/// app answers on its own when open), and the last agy run found something to set up.
fn gemini_setup(v: &VendorFetchStatus) -> Option<GeminiSetup> {
    if !(v.gemini_local.enabled || v.gemini_cli.enabled) || v.gemini_app_running {
        return None;
    }
    let reason = v.gemini_cli_setup?;
    let command = match reason {
        CliSetup::Missing => None,
        CliSetup::SignedOut => v.gemini_agy_path.as_deref().map(shell_quote),
    };
    Some(GeminiSetup { reason, command })
}

/// `path` as one shell word: unchanged when it is plain, else in single quotes.
fn shell_quote(path: &str) -> String {
    let plain = !path.is_empty()
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+=:@%,~".contains(c));
    if plain {
        path.to_owned()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}

/// Why Gemini has no reading, given what its sources last did. The Gemini app being
/// closed is a normal state, never named as a problem.
fn gemini_missing(v: &VendorFetchStatus, side: &SideFetch) -> String {
    if !side.enabled {
        if v.gemini_app_found {
            "Gemini keeps its quota in the Gemini app. Turn this on to ask the app while it is open, or its agy CLI while it is closed (Settings → Limits)."
                .to_owned()
        } else {
            "Gemini keeps its quota in the Gemini app and on gemini.google.com. Turn a source on in Settings."
                .to_owned()
        }
    } else if side.refreshing {
        if v.gemini_app_running {
            "Reading Gemini's quota…".to_owned()
        } else {
            "Reading Gemini's quota from its agy CLI…".to_owned()
        }
    } else if let Some(e) = &side.error {
        e.clone()
    } else {
        "No reading yet.".to_owned()
    }
}

/// `3 free resets · 2 expire Thu 20 Nov`; `None` without any, or once the soonest
/// expiry has passed (the count is stale until the next read).
fn resets_line(r: &ResetCredits, now_ms: u64) -> Option<String> {
    if r.available == 0 || r.next_expiry_ms.is_some_and(|e| e <= now_ms) {
        return None;
    }
    let count = if r.available == 1 {
        "1 free reset".to_owned()
    } else {
        format!("{} free resets", r.available)
    };
    let Some(at) = r.next_expiry_ms else {
        return Some(count);
    };
    let date = local_format(at, "%a %-d %b");
    let when = match (r.expiring, r.available) {
        (1, 1) => format!("expires {date}"),
        (k, n) if k == n => format!("expire {date}"),
        (1, _) => format!("1 expires {date}"),
        (k, _) => format!("{k} expire {date}"),
    };
    Some(format!("{count} · {when}"))
}

/// A tool listed without a reading, with how to get one or that it keeps none.
fn without_reading(agent: Agent) -> Limits {
    let missing = match agent {
        Agent::ClaudeCode => {
            "No reading yet. Claude Code shows its limits only to its status line."
        }
        Agent::Codex => "No reading yet. Codex records its limits while you use it.",
        Agent::Cursor => "No reading yet.",
        Agent::GeminiCli => {
            "No reading yet. Gemini's quota comes from the Gemini app or gemini.google.com (Settings → Limits)."
        }
        _ => "Keeps no limit data on disk.",
    };
    Limits {
        title: usage_label(&agent),
        agent,
        as_of: String::new(),
        at_ms: None,
        stale: None,
        windows: Vec::new(),
        closest: Vec::new(),
        missing: Some(missing.to_owned()),
        source: None,
        detail: None,
        fetch: None,
        last_used_ms: None,
        collapsed: false,
        resets: None,
        side: None,
        hidden_windows: Vec::new(),
        gemini_setup: None,
    }
}

/// Fill `last_used_ms` and `collapsed`, given whether a session of the tool runs now.
fn mark_use(l: &mut Limits, running: bool, now_ms: u64) {
    l.last_used_ms = if running {
        Some(now_ms)
    } else if matches!(
        l.agent,
        Agent::ClaudeCode | Agent::Cursor | Agent::GeminiCli
    ) {
        None // their readings are fetched on a timer; the time says nothing about use
    } else {
        l.at_ms
    };
    l.collapsed = l
        .last_used_ms
        .is_some_and(|t| now_ms.saturating_sub(t) > COLLAPSE_AFTER_DAYS * 24 * 3_600_000);
}

/// Why Claude Code has no reading, given what the limits worker can use.
fn claude_missing(status: &ClaudeFetchStatus) -> &'static str {
    use yardmaster_core::config::ClaudeLimitsSource as S;
    match status.source {
        _ if status.refreshing => "Reading Claude Code's limits…",
        S::Off => "No reading yet. Claude Code shows its limits only to its status line.",
        _ if status.needs_click => "Click Refresh to read Claude Code's sign-in.",
        _ => "No reading yet.",
    }
}

fn shares(
    groups: &[GroupUsage],
    total: u64,
    limit: usize,
    label: impl Fn(&GroupUsage) -> (String, Option<String>),
) -> Vec<Share> {
    groups
        .iter()
        .take(limit)
        .map(|g| {
            let (text, detail) = label(g);
            Share {
                key: g.key.clone(),
                label: text,
                detail,
                value: count_label(g.tokens.total()),
                note: sessions_label(g.sessions),
                percent: percent(g.tokens.total(), total),
                // A row of one agent (every agent row) gets its dot.
                agent: match g.agents.as_slice() {
                    [only] => Some(only.agent.clone()),
                    _ => None,
                },
                parts: agent_parts(&g.agents),
            }
        })
        .collect()
}

fn day_bars(report: &UsageReport) -> Vec<Bar> {
    let max = report
        .days
        .iter()
        .map(|d| d.tokens.total())
        .max()
        .unwrap_or(0);
    report
        .days
        .iter()
        .map(|d| {
            let date = short_date(&d.date);
            bar(
                d.weekday.clone(),
                date.clone(),
                &d.tokens,
                &d.agents,
                max,
                &format!("{} {date}", d.weekday),
                d.sessions,
                d.date == report.to,
            )
        })
        .collect()
}

fn month_bars(report: &UsageReport) -> Vec<Bar> {
    let mut months: BTreeMap<&str, (TokenTotals, usize, Vec<AgentTokens>)> = BTreeMap::new();
    for d in &report.days {
        let entry = months.entry(d.date.get(..7).unwrap_or("")).or_default();
        entry.0.add(&d.tokens);
        // A session active on several days counts once per day here; the tooltip says
        // "session-days" to be honest about it.
        entry.1 += d.sessions;
        for part in &d.agents {
            match entry.2.iter_mut().find(|p| p.agent == part.agent) {
                Some(p) => p.tokens.add(&part.tokens),
                None => entry.2.push(part.clone()),
            }
        }
    }
    for (_, _, parts) in months.values_mut() {
        parts.sort_by(|a, b| vendor_order(&a.agent, &b.agent));
    }
    let max = months
        .values()
        .map(|(t, _, _)| t.total())
        .max()
        .unwrap_or(0);
    let current = report.to.get(..7).unwrap_or("");
    months
        .into_iter()
        .map(|(month, (totals, session_days, parts))| {
            let name = month_name(month);
            let year = month.get(..4).unwrap_or("").to_owned();
            let tokens = totals.total();
            let mut b = bar(
                name.clone(),
                year.clone(),
                &totals,
                &parts,
                max,
                &format!("{name} {year}"),
                0,
                month == current,
            );
            if tokens > 0 {
                b.title = format!(
                    "{name} {year} · {} tokens on {session_days} session-days",
                    count_label(tokens)
                );
            }
            b
        })
        .collect()
}

#[allow(clippy::too_many_arguments)] // one bar's labels; a struct would only rename them
fn bar(
    label: String,
    sub: String,
    totals: &TokenTotals,
    parts: &[AgentTokens],
    max: u64,
    when: &str,
    sessions: usize,
    current: bool,
) -> Bar {
    let tokens = totals.total();
    Bar {
        label,
        sub,
        value: if tokens == 0 {
            String::new()
        } else {
            count_label(tokens)
        },
        percent: percent(tokens, max),
        title: if tokens == 0 {
            format!("{when} · no use")
        } else {
            format!(
                "{when} · {} tokens in {}",
                count_label(tokens),
                sessions_label(sessions)
            )
        },
        current,
        agents: agent_parts(parts),
        kinds: if tokens == 0 {
            Vec::new()
        } else {
            kind_parts(totals)
        },
    }
}

/// One part per agent with use, in the order given.
fn agent_parts(parts: &[AgentTokens]) -> Vec<Part> {
    parts
        .iter()
        .filter(|p| p.tokens.total() > 0)
        .map(|p| Part {
            key: p.agent.label(),
            label: usage_label(&p.agent),
            agent: Some(p.agent.clone()),
            tokens: p.tokens.total(),
            value: count_label(p.tokens.total()),
        })
        .collect()
}

/// Input + output, then cache reads + writes.
fn kind_parts(t: &TokenTotals) -> Vec<Part> {
    let fresh = t.input.saturating_add(t.output);
    let cache = t.cache_read.saturating_add(t.cache_write);
    [
        ("fresh", "Input + output", fresh),
        ("cache", "Cache", cache),
    ]
    .into_iter()
    .map(|(key, label, tokens)| Part {
        key: key.to_owned(),
        label: label.to_owned(),
        agent: None,
        tokens,
        value: count_label(tokens),
    })
    .collect()
}

/// Where a reading came from, as the card says it.
fn source_label(agent: &Agent, r: &RateLimits, s: LimitSource) -> String {
    match (agent, s) {
        // Cursor's two sources are its app's sign-in and a pasted cookie.
        (Agent::Cursor, LimitSource::Oauth) => "Cursor app".to_owned(),
        (Agent::Cursor, LimitSource::Web) => "cookie".to_owned(),
        // Gemini's are the Gemini app (with gemini.google.com too when both
        // answered) and gemini.google.com alone.
        (Agent::GeminiCli, LimitSource::Oauth) => {
            if r.windows
                .iter()
                .any(|w| w.scope.as_deref() == Some(yardmaster_agents::gemini_limits::APP_SCOPE))
            {
                "Gemini app + gemini.google.com".to_owned()
            } else {
                "Gemini app".to_owned()
            }
        }
        (Agent::GeminiCli, LimitSource::Cli) => {
            if r.windows
                .iter()
                .any(|w| w.scope.as_deref() == Some(yardmaster_agents::gemini_limits::APP_SCOPE))
            {
                "agy CLI + gemini.google.com".to_owned()
            } else {
                "agy CLI".to_owned()
            }
        }
        (Agent::GeminiCli, LimitSource::Web) => "gemini.google.com".to_owned(),
        _ => s.label().to_owned(),
    }
}

fn limits(agent: &Agent, r: &RateLimits, now_ms: u64, display: Display) -> Limits {
    const DAY_MS: u64 = 24 * 3_600_000;
    let name = usage_label(agent);
    let title = match r.plan.as_deref().filter(|p| !p.is_empty()) {
        Some(plan) => format!("{name} · {} plan", capitalize(plan)),
        None => name.clone(),
    };
    let detail = (*agent == Agent::ClaudeCode && r.source == Some(LimitSource::Cli)).then(|| {
        "Limited detail: read from Claude Code's /usage screen, without the plan.".to_owned()
    });
    let stale = match agent {
        Agent::ClaudeCode => "Claude Code reports this only while a session is open.".to_owned(),
        Agent::Cursor => "cursor.com has not answered since.".to_owned(),
        Agent::GeminiCli => "Gemini has not answered since.".to_owned(),
        _ => format!("{name} records this only while you use it."),
    };
    let windows: Vec<Meter> = r
        .windows
        .iter()
        .map(|w| meter(w, now_ms, display))
        .collect();
    Limits {
        closest: closest(&windows),
        agent: agent.clone(),
        title,
        as_of: format!("As of {}", local_format(r.at_ms, "%a %-d %b %H:%M")),
        at_ms: Some(r.at_ms),
        stale: (now_ms.saturating_sub(r.at_ms) > DAY_MS).then_some(stale),
        missing: None,
        source: r.source.map(|s| source_label(agent, r, s)),
        detail,
        fetch: None,
        last_used_ms: None,
        collapsed: false,
        resets: r.resets.as_ref().and_then(|x| resets_line(x, now_ms)),
        side: None,
        hidden_windows: Vec::new(),
        gemini_setup: None,
        windows,
    }
}

/// One window of a reading, worded as the settings ask.
fn meter(w: &RateWindow, now_ms: u64, display: Display) -> Meter {
    const DAY_MS: u64 = 24 * 3_600_000;
    let reset_since = w.resets_at_ms.is_some_and(|at| at <= now_ms);
    let reset = match w.resets_at_ms {
        Some(at) if reset_since && now_ms - at < DAY_MS => {
            format!("Reset at {}", local_format(at, "%H:%M"))
        }
        Some(at) if reset_since => format!("Reset {}", local_format(at, "%a %-d %b")),
        Some(at) if !display.clock => format!("Resets in {}", countdown(at - now_ms)),
        Some(at) if at - now_ms < DAY_MS => {
            format!("Resets {}", local_format(at, "%H:%M"))
        }
        Some(at) => format!("Resets {}", local_format(at, "%a %-d %b")),
        None => String::new(),
    };
    let reset_clock = w
        .resets_at_ms
        .filter(|_| !reset_since)
        .map(|at| local_format(at, clock_pattern(at - now_ms)));
    // A window that reset after the newest snapshot is unused: any use since would have
    // written a newer snapshot. Past 100 stays past 100; only the bar stops there.
    let raw = w.used_at(now_ms).clamp(0.0, 9_999.0);
    let used = raw.min(100.0);
    // In 0..=9999 after the clamp; rounding cannot leave the range.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let percent = raw.round() as u16;
    // In 0..=100.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let bar = used.round() as u8;
    let level = Level::of(percent);
    let mut label = capitalize(&window_label(w.window_minutes));
    if let Some(scope) = &w.scope {
        label = format!("{label} · {scope}");
    }
    let (shown, fill) = if display.left {
        (format!("{} left", percent_text(100.0 - used)), 100 - bar)
    } else {
        (format!("{} used", percent_text(raw)), bar)
    };
    Meter {
        key: window_key(w),
        label,
        short: short_window(w),
        used: shown,
        percent,
        fill,
        reset,
        reset_clock,
        resets_at_ms: w.resets_at_ms,
        pace: if display.pace && !reset_since {
            pace(used, w.window_minutes, w.resets_at_ms, now_ms).map(|mut p| {
                if display.left {
                    p.marker = 100 - p.marker;
                }
                p
            })
        } else {
            None
        },
        reset_since,
        level,
        level_label: level.label(percent),
    }
}

/// `strftime` for a reset `ahead_ms` away: the time within a day, weekday and time
/// within a week, the date beyond.
fn clock_pattern(ahead_ms: u64) -> &'static str {
    const DAY_MS: u64 = 24 * 3_600_000;
    if ahead_ms < DAY_MS {
        "%H:%M"
    } else if ahead_ms < 6 * DAY_MS {
        "%a %H:%M"
    } else {
        "%-d %b"
    }
}

/// A window's name for one line of text: `5 h window`, `Weekly window`, or a scoped
/// window's own label (`Weekly · Fable`).
fn short_window(w: &RateWindow) -> String {
    let label = capitalize(&window_label(w.window_minutes));
    if let Some(scope) = &w.scope {
        return format!("{label} · {scope}");
    }
    match w.window_minutes {
        Some(m) if m > 0 && m < 24 * 60 && m % 60 == 0 => format!("{} h window", m / 60),
        _ => format!("{label} window"),
    }
}

/// Window keys nearest their limit first: most used, a window that reset since the
/// reading last; ties keep the windows' order.
fn closest(windows: &[Meter]) -> Vec<String> {
    let mut ranked: Vec<&Meter> = windows.iter().collect();
    let rank = |m: &Meter| u32::from(!m.reset_since) * (u32::from(m.percent) + 1);
    ranked.sort_by_key(|m| std::cmp::Reverse(rank(m)));
    ranked.into_iter().map(|m| m.key.clone()).collect()
}

/// A share in 0–100 as a whole percentage, except that a little use is never shown as
/// none and a little left never as all: `0%`, `<1%`, `37%`, `>99%`, `100%`.
fn percent_text(p: f64) -> String {
    if p > 0.0 && p < 0.5 {
        "<1%".to_owned()
    } else if (99.5..100.0).contains(&p) {
        ">99%".to_owned()
    } else {
        format!("{p:.0}%")
    }
}

/// `45m`, `2h 13m`, `3d 4h`.
fn countdown(ms: u64) -> String {
    let minutes = ms.div_ceil(60_000);
    let (days, hours, mins) = (minutes / 1440, minutes % 1440 / 60, minutes % 60);
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

/// Use against an even spread: how far ahead or behind, and whether it lasts to the
/// reset at the current rate. `None` without a window length and reset time, this
/// early in a window (under 3 % of it gone), where any use looks like a deficit, or
/// with nothing used yet, where "27% in reserve" next to "0% used" only confuses.
#[allow(clippy::cast_precision_loss)] // window lengths in ms are far below 2^52
fn pace(
    used: f64,
    window_minutes: Option<u64>,
    resets_at_ms: Option<u64>,
    now_ms: u64,
) -> Option<Pace> {
    let window_ms = window_minutes? * 60_000;
    let reset = resets_at_ms?;
    let left_ms = reset.checked_sub(now_ms)?;
    let elapsed_ms = window_ms.checked_sub(left_ms)?;
    let expected = elapsed_ms as f64 / window_ms as f64 * 100.0;
    // Under half a percent shows as "0% used".
    if expected < 3.0 || window_ms == 0 || used < 0.5 {
        return None;
    }
    let delta = used - expected;
    let label = if delta.abs() < 2.0 {
        "On pace".to_owned()
    } else if delta > 0.0 {
        format!("{delta:.0}% in deficit")
    } else {
        format!("{:.0}% in reserve", -delta)
    };
    let detail = if used >= 100.0 {
        "Limit reached".to_owned()
    } else {
        let rate = used / elapsed_ms as f64;
        let to_full = (100.0 - used) / rate;
        if to_full >= left_ms as f64 {
            "Lasts until reset".to_owned()
        } else {
            // Positive and below `left_ms`, which fits in a u64.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let ms = to_full as u64;
            format!("Runs out in {}", countdown(ms))
        }
    };
    // In 3..=100: `elapsed_ms` is at most `window_ms`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let marker = expected.round().min(100.0) as u8;
    Some(Pace {
        label,
        detail,
        deficit: delta >= 2.0,
        marker,
    })
}

fn sessions_label(n: usize) -> String {
    format!("{n} {}", if n == 1 { "session" } else { "sessions" })
}

/// `2026-10-03` → `3 Oct`.
fn short_date(date: &str) -> String {
    let day = date.get(8..10).unwrap_or("").trim_start_matches('0');
    format!("{day} {}", month_name(date))
}

/// `2026-10…` → `Oct`.
fn month_name(date: &str) -> String {
    date.get(5..7)
        .and_then(|m| m.parse::<usize>().ok())
        .and_then(|m| MONTHS.get(m.wrapping_sub(1)))
        .map_or_else(String::new, |m| (*m).to_owned())
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use yardmaster_agents::{DayUsage, RateWindow, SessionUsage, TokenTotals};

    use super::*;

    fn keys(rows: &[Limits]) -> Vec<String> {
        rows.iter().map(|l| limits_key(&l.agent)).collect()
    }

    #[test]
    fn user_order_goes_first_and_the_rest_keep_their_order() {
        let rows = || {
            vec![
                without_reading(Agent::ClaudeCode),
                without_reading(Agent::Codex),
                without_reading(Agent::Cursor),
                without_reading(Agent::GeminiCli),
            ]
        };
        let order = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            keys(&order_limits(rows(), &[])),
            ["claude-code", "codex", "cursor", "gemini-cli"]
        );
        assert_eq!(
            keys(&order_limits(
                rows(),
                &order(&["cursor", "nope", "claude-code", "cursor"])
            )),
            ["cursor", "claude-code", "codex", "gemini-cli"]
        );
    }

    #[test]
    fn hidden_tools_are_left_out_and_unknown_ids_ignored() {
        let rows = vec![
            without_reading(Agent::ClaudeCode),
            without_reading(Agent::Cursor),
            without_reading(Agent::Other("mine".into())),
        ];
        let hidden = ["cursor".to_owned(), "mine".to_owned(), "zzz".to_owned()];
        assert_eq!(keys(&without_hidden(rows, &hidden)), ["claude-code"]);
    }

    fn tokens(input: u64) -> TokenTotals {
        TokenTotals {
            input,
            ..TokenTotals::default()
        }
    }

    fn day(date: &str, weekday: &str, n: u64, sessions: usize) -> DayUsage {
        DayUsage {
            date: date.into(),
            weekday: weekday.into(),
            tokens: tokens(n),
            sessions,
            agents: if n == 0 {
                Vec::new()
            } else {
                vec![AgentTokens {
                    agent: Agent::Codex,
                    tokens: tokens(n),
                }]
            },
        }
    }

    fn codex(n: u64) -> AgentTokens {
        AgentTokens {
            agent: Agent::Codex,
            tokens: tokens(n),
        }
    }

    fn request(days: u32) -> UsageRequest {
        UsageRequest { days, agent: None }
    }

    #[test]
    fn every_tool_gets_limits_or_a_note() {
        let claude = RateLimits {
            at_ms: 0,
            plan: None,
            windows: vec![RateWindow {
                used_percent: 13.4,
                window_minutes: Some(300),
                resets_at_ms: None,
                scope: None,
            }],
            source: None,
            resets: None,
        };
        let stored = [AgentLimits {
            agent: Agent::ClaudeCode,
            limits: claude,
        }];
        let sessions = [
            Session::new(Agent::GeminiCli, "g".into(), PathBuf::from("g")),
            Session::new(Agent::Codex, "c".into(), PathBuf::from("c")),
        ];
        let all = all_limits(&sessions, None, &stored, None, 0, Display::default());
        let names: Vec<_> = all.iter().map(|l| l.title.as_str()).collect();
        assert_eq!(names, ["Claude Code", "Codex", "Gemini"]);
        assert_eq!(all[0].windows[0].used, "13% used");
        assert!(all[0].missing.is_none());
        assert!(all[1].windows.is_empty(), "{:?}", all[1].windows);
        assert!(all[1]
            .missing
            .as_deref()
            .unwrap()
            .starts_with("No reading yet"));
        assert!(all[2]
            .missing
            .as_deref()
            .unwrap()
            .contains("gemini.google.com"));
        // No Claude sessions and no reading: not listed; a filter keeps one tool.
        assert!(
            all_limits(&sessions, None, &[], None, 0, Display::default())
                .iter()
                .all(|l| l.agent != Agent::ClaudeCode)
        );
        let only = all_limits(
            &sessions,
            Some(&Agent::Antigravity),
            &stored,
            None,
            0,
            Display::default(),
        );
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].agent, Agent::GeminiCli);
    }

    #[test]
    fn resets_read_as_a_count_and_the_soonest_expiry() {
        let r = |available, next_expiry_ms, expiring| ResetCredits {
            available,
            next_expiry_ms,
            expiring,
        };
        let at = 10 * 86_400_000;
        let date = local_format(at, "%a %-d %b");
        assert_eq!(resets_line(&r(2, None, 0), 0).unwrap(), "2 free resets");
        assert_eq!(
            resets_line(&r(1, Some(at), 1), 0).unwrap(),
            format!("1 free reset · expires {date}")
        );
        assert_eq!(
            resets_line(&r(3, Some(at), 2), 0).unwrap(),
            format!("3 free resets · 2 expire {date}")
        );
        assert_eq!(
            resets_line(&r(2, Some(at), 2), 0).unwrap(),
            format!("2 free resets · expire {date}")
        );
        // Past the soonest expiry the count is stale: nothing is said.
        assert!(resets_line(&r(2, Some(at), 1), at).is_none());
    }

    #[test]
    fn cursor_is_listed_once_it_can_have_a_reading() {
        let mut vendor = VendorFetchStatus::default();
        let none = live_limits(&[], &[], 0, Display::default(), None, Some(&vendor));
        assert!(none.iter().all(|l| l.agent != Agent::Cursor));
        vendor.cursor_app_found = true;
        let off = live_limits(&[], &[], 0, Display::default(), None, Some(&vendor));
        let cursor = off.iter().find(|l| l.agent == Agent::Cursor).unwrap();
        assert!(cursor.missing.as_deref().unwrap().contains("Turn this on"));
        assert_eq!(cursor.side.as_ref().map(|s| s.enabled), Some(false));
        vendor.cursor.enabled = true;
        vendor.cursor.error = Some("cursor.com answered HTTP 500.".to_owned());
        let failed = live_limits(&[], &[], 0, Display::default(), None, Some(&vendor));
        let cursor = failed.iter().find(|l| l.agent == Agent::Cursor).unwrap();
        assert_eq!(
            cursor.missing.as_deref(),
            Some("cursor.com answered HTTP 500.")
        );
        // Codex carries its reset fetch only when that is on.
        let codex = failed.iter().find(|l| l.agent == Agent::Codex).unwrap();
        assert!(codex.side.is_none());
    }

    #[test]
    fn gemini_setup_shows_only_with_the_app_closed_and_a_setup_to_do() {
        let find = |v: &VendorFetchStatus| {
            live_limits(&[], &[], 0, Display::default(), None, Some(v))
                .into_iter()
                .find(|l| l.agent == Agent::GeminiCli)
                .unwrap()
        };
        let mut v = VendorFetchStatus {
            gemini_app_found: true,
            gemini_cli_setup: Some(CliSetup::SignedOut),
            gemini_agy_path: Some("/Applications/Gemini.app/Contents/Helpers/agy".to_owned()),
            ..VendorFetchStatus::default()
        };
        // Source off: nothing.
        assert!(find(&v).gemini_setup.is_none());
        v.gemini_local.enabled = true;
        v.gemini_cli.enabled = true;
        let row = find(&v);
        assert_eq!(
            row.gemini_setup,
            Some(GeminiSetup {
                reason: CliSetup::SignedOut,
                command: Some("/Applications/Gemini.app/Contents/Helpers/agy".to_owned()),
            })
        );
        assert!(!row.missing.unwrap().contains("not running"));
        // The app open: it answers by itself.
        v.gemini_app_running = true;
        assert!(find(&v).gemini_setup.is_none());
        v.gemini_app_running = false;
        // Nothing to set up.
        v.gemini_cli_setup = None;
        assert!(find(&v).gemini_setup.is_none());
        // Missing agy has no command; a path with spaces is quoted.
        v.gemini_cli_setup = Some(CliSetup::Missing);
        assert_eq!(find(&v).gemini_setup.unwrap().command, None);
        v.gemini_cli_setup = Some(CliSetup::SignedOut);
        v.gemini_agy_path = Some("/Users/a b/it's/agy".to_owned());
        assert_eq!(
            find(&v).gemini_setup.unwrap().command.as_deref(),
            Some("'/Users/a b/it'\\''s/agy'")
        );
        // Every other agent never has one.
        let rows = live_limits(&[], &[], 0, Display::default(), None, Some(&v));
        assert!(rows
            .iter()
            .filter(|l| l.agent != Agent::GeminiCli)
            .all(|l| l.gemini_setup.is_none()));
        // No reading yet, source on, app closed: neutral wording while refreshing.
        v.gemini_cli_setup = None;
        v.gemini_cli.refreshing = true;
        assert_eq!(
            find(&v).missing.as_deref(),
            Some("Reading Gemini's quota from its agy CLI…")
        );
        v.gemini_cli.refreshing = false;
        assert_eq!(find(&v).missing.as_deref(), Some("No reading yet."));
    }

    #[test]
    fn an_old_gemini_error_is_not_shown_beside_a_newer_reading() {
        let stale = SideFetch {
            enabled: true,
            error: Some("Could not reach the Gemini app.".to_owned()),
            checked_ms: Some(100),
            ..SideFetch::default()
        };
        let sources = [("Gemini app", &stale)];
        // agy read the quota at 200, after the app's failed check at 100.
        let found = gemini_errors(&sources, Some(200));
        assert!(found.is_empty(), "{found:?}");
        // No reading, or a reading older than the check: the error stays.
        assert_eq!(gemini_errors(&sources, None).len(), 1);
        assert_eq!(gemini_errors(&sources, Some(100)).len(), 1);
        assert_eq!(gemini_errors(&sources, Some(50)).len(), 1);
        // A source that is off never shows one.
        let off = SideFetch {
            enabled: false,
            ..stale
        };
        let found = gemini_errors(&[("Gemini app", &off)], None);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn gemini_is_one_card_for_the_cli_and_the_gemini_app() {
        let mut vendor = VendorFetchStatus::default();
        let none = live_limits(&[], &[], 0, Display::default(), None, Some(&vendor));
        assert!(none.iter().all(|l| l.agent != Agent::GeminiCli));
        // The Gemini app's agent running lists Gemini, not Antigravity.
        let running = live_limits(
            &[],
            &[Agent::Antigravity, Agent::GeminiCli],
            0,
            Display::default(),
            None,
            Some(&vendor),
        );
        assert_eq!(
            running
                .iter()
                .filter(|l| matches!(l.agent, Agent::GeminiCli | Agent::Antigravity))
                .map(|l| l.title.as_str())
                .collect::<Vec<_>>(),
            ["Gemini"]
        );
        vendor.gemini_app_found = true;
        let off = live_limits(&[], &[], 0, Display::default(), None, Some(&vendor));
        let gemini = off.iter().find(|l| l.agent == Agent::GeminiCli).unwrap();
        assert!(gemini.missing.as_deref().unwrap().contains("Turn this on"));
        vendor.gemini_local.enabled = true;
        vendor.gemini_local.error = Some("Could not reach the Gemini app.".to_owned());
        vendor.gemini_web.enabled = true;
        vendor.gemini_web.error = Some("Signed out.".to_owned());
        vendor.gemini_web.checked_ms = Some(5);
        let failed = live_limits(&[], &[], 0, Display::default(), None, Some(&vendor));
        let gemini = failed.iter().find(|l| l.agent == Agent::GeminiCli).unwrap();
        let side = gemini.side.as_ref().unwrap();
        assert!(side.enabled);
        assert_eq!(side.checked_ms, Some(5));
        assert_eq!(
            gemini.missing.as_deref(),
            Some("Gemini app: Could not reach the Gemini app. gemini.google.com: Signed out.")
        );
        // With a reading from both sources, the card names both.
        let reading = AgentLimits {
            agent: Agent::GeminiCli,
            limits: RateLimits {
                at_ms: 0,
                plan: Some("Google AI Pro".to_owned()),
                source: Some(LimitSource::Oauth),
                windows: vec![yardmaster_agents::RateWindow {
                    used_percent: 10.0,
                    window_minutes: Some(300),
                    resets_at_ms: None,
                    scope: Some(yardmaster_agents::gemini_limits::APP_SCOPE.to_owned()),
                }],
                resets: None,
            },
        };
        let read = live_limits(&[reading], &[], 0, Display::default(), None, Some(&vendor));
        let gemini = read.iter().find(|l| l.agent == Agent::GeminiCli).unwrap();
        assert_eq!(gemini.title, "Gemini · Google AI Pro plan");
        assert_eq!(
            gemini.source.as_deref(),
            Some("Gemini app + gemini.google.com")
        );
        assert!(gemini.missing.is_none());
    }

    #[test]
    fn unused_tools_collapse_and_sink() {
        const DAY: u64 = 24 * 3_600_000;
        let reading = |agent, at_ms| AgentLimits {
            agent,
            limits: RateLimits {
                at_ms,
                plan: None,
                windows: Vec::new(),
                source: None,
                resets: None,
            },
        };
        let now = 100 * DAY;
        let readings = [
            reading(Agent::Codex, now - 39 * DAY),
            reading(Agent::GeminiCli, now - DAY),
        ];
        let all = live_limits(
            &readings,
            &[Agent::GeminiCli],
            now,
            Display::default(),
            None,
            None,
        );
        let order: Vec<_> = all.iter().map(|l| (l.agent.clone(), l.collapsed)).collect();
        // Claude Code (no use signal) first, then the recent one, the 39-day-old last.
        assert_eq!(
            order,
            [
                (Agent::ClaudeCode, false),
                (Agent::GeminiCli, false),
                (Agent::Codex, true)
            ]
        );
        assert_eq!(all[2].last_used_ms, Some(now - 39 * DAY));
        // A running session counts as used now, whatever the old reading says.
        let live = live_limits(
            &readings,
            &[Agent::Codex],
            now,
            Display::default(),
            None,
            None,
        );
        assert!(live.iter().all(|l| !l.collapsed));
    }

    #[test]
    fn live_limits_always_list_claude_and_codex() {
        let codex = AgentLimits {
            agent: Agent::Codex,
            limits: RateLimits {
                at_ms: 5,
                plan: None,
                windows: vec![RateWindow {
                    used_percent: 44.0,
                    window_minutes: Some(300),
                    resets_at_ms: None,
                    scope: None,
                }],
                source: None,
                resets: None,
            },
        };
        let running = [
            Agent::OpenCode,
            Agent::GeminiCli,
            Agent::ClaudeCode,
            Agent::OpenCode,
        ];
        let all = live_limits(&[codex], &running, 10, Display::default(), None, None);
        let agents: Vec<_> = all.iter().map(|l| l.agent.clone()).collect();
        assert_eq!(
            agents,
            [
                Agent::ClaudeCode,
                Agent::GeminiCli,
                Agent::OpenCode,
                Agent::Codex,
            ]
        );
        // No reading: a note and no windows, never a made-up 0 %.
        assert!(all[0].windows.is_empty() && all[0].missing.is_some());
        assert_eq!(all[0].at_ms, None);
        assert_eq!(all[3].windows[0].percent, 44);
        assert_eq!(all[3].at_ms, Some(5));
        assert!(all[1]
            .missing
            .as_deref()
            .unwrap()
            .contains("gemini.google.com"));
        assert_eq!(
            all[2].missing.as_deref(),
            Some("Keeps no limit data on disk.")
        );
        assert_eq!(
            live_limits(&[], &[], 0, Display::default(), None, None).len(),
            2
        );
    }

    fn report() -> UsageReport {
        UsageReport {
            from: Some("2026-09-30".into()),
            to: "2026-10-01".into(),
            total: tokens(3_000),
            session_count: 2,
            days: vec![
                day("2026-09-30", "Wed", 0, 0),
                day("2026-10-01", "Thu", 3_000, 2),
            ],
            agents: vec![GroupUsage {
                key: "Codex".into(),
                tokens: tokens(3_000),
                sessions: 2,
                agents: vec![codex(3_000)],
            }],
            projects: vec![
                GroupUsage {
                    key: "/home/me/app".into(),
                    tokens: tokens(2_000),
                    sessions: 1,
                    agents: vec![codex(2_000)],
                },
                GroupUsage {
                    key: String::new(),
                    tokens: tokens(1_000),
                    sessions: 1,
                    agents: vec![codex(1_000)],
                },
            ],
            models: vec![GroupUsage {
                key: String::new(),
                tokens: tokens(3_000),
                sessions: 2,
                agents: vec![codex(3_000)],
            }],
            providers: vec![GroupUsage {
                key: "OpenAI".into(),
                tokens: tokens(3_000),
                sessions: 2,
                agents: vec![codex(3_000)],
            }],
            sessions: vec![SessionUsage {
                index: 0,
                agent: Agent::Codex,
                id: "abc".into(),
                cwd: Some(PathBuf::from("/home/me/app")),
                tokens: tokens(2_000),
                last_ms: 0,
            }],
            rate_limits: None,
            untracked: vec![yardmaster_agents::UntrackedAgent {
                agent: Agent::Cursor,
                label: "Cursor".into(),
                sessions: 1,
            }],
        }
    }

    #[test]
    fn labels() {
        let mut s = Session::new(Agent::Codex, "abc".into(), PathBuf::from("abc"));
        s.first_prompt = Some("fix the build".into());
        let home = PathBuf::from("/home/me");
        let p = payload(
            &report(),
            &[s],
            &request(2),
            0,
            Some(&home),
            &[],
            Display::default(),
        );
        assert_eq!(p.total, "3.0k");
        assert_eq!(p.summary, "tokens in 2 sessions · 30 Sep – 1 Oct");
        assert_eq!(p.chart_title, "Per day");
        assert_eq!(p.bars[0].value, "");
        assert_eq!(p.bars[0].title, "Wed 30 Sep · no use");
        assert_eq!(p.bars[1].percent, 100);
        assert!(p.bars[1].current);
        assert_eq!(p.projects[0].label, "app");
        assert_eq!(p.projects[0].detail.as_deref(), Some("~/app"));
        assert_eq!(p.projects[0].percent, 67);
        assert_eq!(p.projects[1].label, "No folder recorded");
        assert_eq!(p.models[0].label, "Model not recorded");
        assert_eq!(p.providers[0].label, "OpenAI");
        assert_eq!(p.sessions[0].label, "fix the build");
        assert_eq!(p.sessions[0].key, "codex:abc");
        assert_eq!(p.sessions[0].note, "Codex");
        assert_eq!(
            p.untracked,
            ["Not counted: 1 Cursor session (Cursor keeps no token counts on disk; turn on Cursor in Settings → Limits to read them from cursor.com)"]
        );

        let today = payload(
            &report(),
            &[],
            &request(1),
            0,
            None,
            &[],
            Display::default(),
        );
        assert!(today.bars.is_empty(), "{:?}", today.bars);
        assert_eq!(today.summary, "tokens in 2 sessions · today");

        let all = payload(
            &report(),
            &[],
            &request(0),
            0,
            None,
            &[],
            Display::default(),
        );
        assert_eq!(all.chart_title, "Per month");
        assert_eq!(
            all.bars
                .iter()
                .map(|b| b.label.as_str())
                .collect::<Vec<_>>(),
            ["Sep", "Oct"]
        );
        assert!(all.bars[1].current);
    }

    #[test]
    fn bars_and_rows_split_by_agent_and_kind() {
        let mut r = report();
        r.total.cache_read = 1_000;
        r.days[1].tokens.cache_read = 1_000;
        let p = payload(&r, &[], &request(2), 0, None, &[], Display::default());
        assert_eq!(p.chart_agents.len(), 1);
        assert_eq!(p.chart_agents[0].label, "Codex");
        assert_eq!(p.chart_agents[0].agent, Some(Agent::Codex));
        let kinds: Vec<_> = p
            .chart_kinds
            .iter()
            .map(|k| (k.key.as_str(), k.tokens))
            .collect();
        assert_eq!(kinds, [("fresh", 3_000), ("cache", 1_000)]);
        // An empty day has no parts; a used day has one per agent and both kinds.
        assert!(
            p.bars[0].agents.is_empty() && p.bars[0].kinds.is_empty(),
            "expected nothing"
        );
        assert_eq!(p.bars[1].agents[0].value, "3.0k");
        assert_eq!(p.bars[1].kinds[1].tokens, 1_000);
        // Agent rows get their dot; sessions carry their agent too.
        assert_eq!(p.agents[0].agent, Some(Agent::Codex));
        assert_eq!(p.sessions[0].agent, Some(Agent::Codex));
        assert_eq!(p.sessions[0].parts[0].tokens, 2_000);
        // Months merge each agent's days into one part.
        let all = payload(&r, &[], &request(0), 0, None, &[], Display::default());
        assert_eq!(all.bars[1].agents.len(), 1);
        assert_eq!(all.bars[1].agents[0].tokens, 3_000);
    }

    #[test]
    fn limits_say_how_old_they_are() {
        const HOUR: u64 = 3_600_000;
        let now = 1_000 * HOUR;
        let r = RateLimits {
            at_ms: now - 30 * HOUR,
            plan: Some("plus".into()),
            windows: vec![
                RateWindow {
                    used_percent: 42.6,
                    window_minutes: Some(300),
                    resets_at_ms: Some(now - HOUR),
                    scope: None,
                },
                RateWindow {
                    used_percent: 120.0,
                    window_minutes: Some(10_080),
                    resets_at_ms: None,
                    scope: None,
                },
            ],
            source: None,
            resets: None,
        };
        let l = limits(&Agent::Codex, &r, now, Display::default());
        assert_eq!(l.title, "Codex · Plus plan");
        assert!(l.as_of.starts_with("As of "));
        assert!(l.stale.is_some());
        assert_eq!(l.windows[0].label, "5-hour");
        assert_eq!(l.windows[0].used, "0% used");
        assert_eq!(l.windows[0].percent, 0);
        assert!(l.windows[0].reset.starts_with("Reset at "));
        assert!(l.windows[0].reset_since);
        assert_eq!(l.windows[0].short, "5 h window");
        assert_eq!(l.windows[0].reset_clock, None, "past resets have no clock");
        assert_eq!(l.windows[1].label, "Weekly");
        assert_eq!(l.windows[1].short, "Weekly window");
        // Over the limit stays over: only the bar stops at 100.
        assert_eq!(l.windows[1].percent, 120);
        assert_eq!(l.windows[1].fill, 100);
        assert_eq!(l.windows[1].used, "120% used");
        assert_eq!(l.windows[1].reset, "");
        assert_eq!(l.windows[0].level, Level::Ok);
        assert_eq!(l.windows[0].level_label, None);
        assert_eq!(l.windows[1].level, Level::Over);
        assert_eq!(l.windows[1].level_label.as_deref(), Some("Over limit"));
        assert_eq!(l.closest, ["10080", "300"], "a reset window counts last");

        let left = Display {
            left: true,
            ..Display::default()
        };
        let l = limits(&Agent::Codex, &r, now, left);
        assert_eq!(l.windows[1].used, "0% left");
        assert_eq!(l.windows[1].fill, 0);

        let fresh = limits(
            &Agent::Codex,
            &RateLimits { at_ms: now, ..r },
            now,
            Display::default(),
        );
        assert!(fresh.stale.is_none());
    }

    #[test]
    fn limit_levels() {
        assert_eq!(Level::of(0), Level::Ok);
        assert_eq!(Level::of(74), Level::Ok);
        assert_eq!(Level::of(75), Level::Near);
        assert_eq!(Level::of(89), Level::Near);
        assert_eq!(Level::of(90), Level::Over);
        assert_eq!(Level::of(100), Level::Over);
        assert_eq!(Level::of(130), Level::Over);
        assert_eq!(Level::Over.label(100).as_deref(), Some("At limit"));
        assert_eq!(Level::Over.label(101).as_deref(), Some("Over limit"));
    }

    #[test]
    fn closest_windows_and_clock_resets() {
        const HOUR: u64 = 3_600_000;
        let now = 1_000 * HOUR;
        let window = |used: f64, minutes: u64, resets: u64, scope: Option<&str>| RateWindow {
            used_percent: used,
            window_minutes: Some(minutes),
            resets_at_ms: Some(resets),
            scope: scope.map(str::to_owned),
        };
        let r = RateLimits {
            at_ms: now,
            plan: None,
            windows: vec![
                window(40.0, 300, now + 2 * HOUR, None),
                window(78.0, 10_080, now + 50 * HOUR, Some("Fable")),
                window(60.0, 10_080, now + 200 * HOUR, None),
            ],
            source: None,
            resets: None,
        };
        let l = limits(&Agent::ClaudeCode, &r, now, Display::default());
        assert_eq!(l.closest, ["10080:Fable", "10080", "300"]);
        let fable = &l.windows[1];
        assert_eq!(fable.short, "Weekly · Fable");
        assert_eq!(fable.resets_at_ms, Some(now + 50 * HOUR));
        assert_eq!(
            fable.reset_clock.as_deref(),
            Some(local_format(now + 50 * HOUR, "%a %H:%M").as_str())
        );
        assert_eq!(
            l.windows[0].reset_clock.as_deref(),
            Some(local_format(now + 2 * HOUR, "%H:%M").as_str())
        );
        assert_eq!(
            l.windows[2].reset_clock.as_deref(),
            Some(local_format(now + 200 * HOUR, "%-d %b").as_str())
        );
    }

    #[test]
    fn dates() {
        assert_eq!(short_date("2026-10-03"), "3 Oct");
        assert_eq!(short_date("2026-12-25"), "25 Dec");
        assert_eq!(month_name("2026-13"), "");
        assert_eq!(capitalize("weekly"), "Weekly");
    }

    #[test]
    fn pace_compares_use_with_an_even_spread() {
        const H: u64 = 3_600_000;
        // Five-hour window, 2.5 h gone (50 % expected).
        let p = pace(70.0, Some(300), Some(10 * H), 10 * H - 150 * 60_000).unwrap();
        assert_eq!(p.label, "20% in deficit");
        assert!(p.deficit);
        assert_eq!(p.marker, 50, "an even spread is halfway through");
        assert!(p.detail.starts_with("Runs out in"), "{}", p.detail);
        let p = pace(30.0, Some(300), Some(10 * H), 10 * H - 150 * 60_000).unwrap();
        assert_eq!(
            (p.label.as_str(), p.detail.as_str()),
            ("20% in reserve", "Lasts until reset")
        );
        assert!(!p.deficit);
        assert_eq!(
            pace(51.0, Some(300), Some(10 * H), 10 * H - 150 * 60_000)
                .unwrap()
                .label,
            "On pace"
        );
        // Too early in the window, or no reset time: nothing to say.
        assert!(pace(5.0, Some(300), Some(10 * H), 10 * H - 299 * 60_000).is_none());
        assert!(pace(5.0, Some(300), None, 0).is_none());
        // Nothing used yet (Cursor's month, 27 % gone): no "27% in reserve".
        let month = 30 * 24 * 60;
        let now = 27 * 24 * H;
        assert!(pace(0.0, Some(month), Some(30 * 24 * H), now).is_none());
        assert!(pace(0.4, Some(month), Some(30 * 24 * H), now).is_none());
        assert!(pace(1.0, Some(month), Some(30 * 24 * H), now).is_some());
        assert_eq!(countdown(45 * 60_000), "45m");
        assert_eq!(countdown(2 * H + 13 * 60_000), "2h 13m");
        assert_eq!(countdown(76 * H), "3d 4h");
    }

    #[test]
    fn left_and_scope_follow_the_settings() {
        let r = RateLimits {
            at_ms: 0,
            plan: None,
            windows: vec![RateWindow {
                used_percent: 40.0,
                window_minutes: Some(10_080),
                resets_at_ms: Some(2 * 3_600_000),
                scope: Some("Sonnet".into()),
            }],
            source: Some(LimitSource::Cli),
            resets: None,
        };
        let shown = Display {
            left: true,
            clock: false,
            pace: false,
        };
        let l = limits(&Agent::ClaudeCode, &r, 0, shown);
        let m = &l.windows[0];
        assert_eq!(
            (m.label.as_str(), m.used.as_str(), m.fill, m.percent),
            ("Weekly · Sonnet", "60% left", 60, 40)
        );
        assert_eq!(m.reset, "Resets in 2h 0m");
        assert!(m.pace.is_none());
        assert_eq!(l.source.as_deref(), Some("CLI"));
        assert!(l.detail.is_some());
    }

    fn window(minutes: Option<u64>, scope: Option<&str>) -> RateWindow {
        RateWindow {
            used_percent: 10.0,
            window_minutes: minutes,
            resets_at_ms: None,
            scope: scope.map(str::to_owned),
        }
    }

    #[test]
    fn little_use_is_never_shown_as_none() {
        assert_eq!(percent_text(0.0), "0%");
        assert_eq!(percent_text(0.25), "<1%");
        assert_eq!(percent_text(0.6), "1%");
        assert_eq!(percent_text(37.4), "37%");
        assert_eq!(percent_text(99.75), ">99%");
        assert_eq!(percent_text(100.0), "100%");
    }

    #[test]
    fn window_keys_name_length_and_scope() {
        assert_eq!(window_key(&window(Some(300), None)), "300");
        assert_eq!(
            window_key(&window(Some(10_080), Some("Fable"))),
            "10080:Fable"
        );
        assert_eq!(
            window_key(&window(None, Some("Gemini app"))),
            "usage:Gemini app"
        );
        assert_eq!(window_key(&window(Some(0), None)), "usage");
    }

    fn arranged_rows() -> Vec<Limits> {
        let claude = RateLimits {
            at_ms: 1,
            plan: None,
            windows: vec![
                window(Some(300), None),
                window(Some(10_080), None),
                window(Some(10_080), Some("Fable")),
            ],
            source: None,
            resets: None,
        };
        let gemini = RateLimits {
            windows: vec![window(Some(300), Some("Gemini models"))],
            ..claude.clone()
        };
        vec![
            limits(&Agent::ClaudeCode, &claude, 2, Display::default()),
            limits(&Agent::GeminiCli, &gemini, 2, Display::default()),
        ]
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    fn meter_keys(l: &Limits) -> Vec<&str> {
        l.windows.iter().map(|m| m.key.as_str()).collect()
    }

    #[test]
    fn windows_follow_the_order_and_unlisted_keep_theirs() {
        let rows = arrange_windows(
            arranged_rows(),
            &ids(&["claude-code/10080:Fable", "nope/1", "claude-code/10080"]),
            &[],
        );
        assert_eq!(meter_keys(&rows[0]), ["10080:Fable", "10080", "300"]);
        // Another tool is untouched.
        assert_eq!(meter_keys(&rows[1]), ["300:Gemini models"]);
    }

    #[test]
    fn hidden_windows_move_to_the_hidden_list() {
        let rows = arrange_windows(
            arranged_rows(),
            &[],
            &ids(&["claude-code/10080:Fable", "gemini-cli/missing", "codex/300"]),
        );
        assert_eq!(meter_keys(&rows[0]), ["300", "10080"]);
        assert_eq!(rows[0].hidden_windows.len(), 1);
        assert_eq!(rows[0].hidden_windows[0].key, "10080:Fable");
        assert_eq!(rows[0].hidden_windows[0].label, "Weekly · Fable");
        assert_eq!(meter_keys(&rows[1]), ["300:Gemini models"]);
        assert!(
            rows[1].hidden_windows.is_empty(),
            "{:?}",
            rows[1].hidden_windows
        );
    }

    #[test]
    fn sessions_known_only_from_the_ledger_are_titled_and_add_no_limits() {
        let mut gone = Session::new(Agent::Pi, "p1".into(), PathBuf::from("/t/p1.jsonl"));
        gone.cwd = Some(PathBuf::from("/w/app"));
        gone.usage = vec![yardmaster_agents::UsageSlot {
            start_ms: 1_790_985_600_000,
            model: Some("claude-x".into()),
            tokens: tokens(40),
        }];
        let mut ledger = Ledger::default();
        ledger.record(&[gone], 1);
        let sessions = ledger.apply(Vec::new());
        let options = UsageOptions::default();
        let report = yardmaster_agents::usage(&sessions, &options);
        assert_eq!(report.total.input, 40);
        let payload = payload(
            &report,
            &sessions,
            &request(0),
            0,
            None,
            &[],
            Display::default(),
        );
        assert_eq!(payload.sessions[0].label, "Transcript deleted");
        let titles: Vec<_> = payload.limits.iter().map(|l| l.title.as_str()).collect();
        assert!(!titles.contains(&"Pi"), "{titles:?}");
    }

    #[test]
    fn claude_setup_clears_missing_note_and_carries_setup() {
        let status = ClaudeFetchStatus {
            setup: Some(yardmaster_agents::claude_limits::ClaudeSetup::SignedOut),
            ..ClaudeFetchStatus::default()
        };
        let rows = live_limits(&[], &[], 0, Display::default(), Some(&status), None);
        let claude = rows.iter().find(|l| l.agent == Agent::ClaudeCode).unwrap();
        assert_eq!(claude.missing, None);
        assert_eq!(
            claude.fetch.as_ref().and_then(|f| f.setup),
            Some(yardmaster_agents::claude_limits::ClaudeSetup::SignedOut)
        );
    }
}
