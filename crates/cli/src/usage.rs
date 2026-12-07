//! `yardmaster usage`: tokens per day, project, model, or session; `yardmaster limits`:
//! each tool's plan limits, and the relay that keeps Claude Code's.

use std::fmt::Write as _;
use std::path::PathBuf;

use clap::{Subcommand, ValueEnum};
use comfy_table::{Cell, CellAlignment, Table};
use yardmaster_agents::usage::{local_format, window_label};
use yardmaster_agents::{usage, AgentLimits, RateLimits, TokenTotals, UsageOptions, UsageReport};
use yardmaster_core::config::ClaudeLimitsSource;
use yardmaster_core::{Agent, Config};

use super::{human_count, plural, settings, truncate, ui, CliAgent};

/// How `yardmaster usage` breaks the period down.
#[derive(Clone, Copy, Default, ValueEnum)]
pub(crate) enum By {
    #[default]
    Day,
    Agent,
    Project,
    Model,
    /// The company behind the model (Anthropic, DeepSeek, Moonshot AI, …)
    Provider,
    Session,
}

pub(crate) fn run(
    json: bool,
    days: u32,
    by: By,
    agent: Option<CliAgent>,
    project: Option<PathBuf>,
    limit: usize,
) -> anyhow::Result<()> {
    let scan = yardmaster_agents::scan_all();
    let options = UsageOptions {
        days,
        agent: agent.map(CliAgent::agent),
        project,
    };
    // The app's usage ledger keeps sessions whose transcripts were deleted; read only.
    let sessions = yardmaster_agents::ledger::with_saved(scan.sessions);
    // Cursor's tokens, as the app last read them from cursor.com; read only.
    let sessions = yardmaster_agents::cursor_usage::with_account_here(sessions);
    let report = usage(&sessions, &options);
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    println!("{}", heading(&report, days));
    if report.session_count > 0 {
        let mut table = ui::table();
        let first = match by {
            By::Day => "DAY",
            By::Agent => "AGENT",
            By::Project => "PROJECT",
            By::Model => "MODEL",
            By::Provider => "PROVIDER",
            By::Session => "SESSION",
        };
        table.set_header([
            first,
            "TOTAL",
            "INPUT",
            "OUTPUT",
            "CACHE READ",
            "CACHE WRITE",
            "SESSIONS",
        ]);
        let rows = rows(&report, &sessions, by);
        let shown = if limit == 0 { rows.len() } else { limit };
        for (label, tokens, sessions) in rows.iter().take(shown) {
            table.add_row(token_row(label.clone(), tokens, sessions));
        }
        right_align(&mut table);
        println!("{table}");
        if rows.len() > shown {
            println!("{}", ui::more(rows.len() - shown, "", "smaller"));
        }
        if report.agents.len() > 1 {
            let split = report
                .agents
                .iter()
                .map(|a| format!("{} {}", a.key, human_count(a.tokens.total())))
                .collect::<Vec<_>>()
                .join(" · ");
            println!("{split}");
        }
    }
    for u in &report.untracked {
        let noun = if u.sessions == 1 {
            "session"
        } else {
            "sessions"
        };
        let hint = if u.agent == yardmaster_core::Agent::Cursor {
            "; turn on Cursor in the app's Settings → Limits to read them from cursor.com"
        } else {
            ""
        };
        println!(
            "Not counted: {} {} {noun} ({} keeps no token counts on disk{hint})",
            u.sessions, u.label, u.label
        );
    }
    let claude = yardmaster_core::config::data_dir()
        .as_deref()
        .and_then(yardmaster_agents::claude_limits);
    for (agent, limits) in [
        (Agent::ClaudeCode, claude.as_ref()),
        (Agent::Codex, report.rate_limits.as_ref()),
    ] {
        if let Some(limits) = limits {
            println!("{}", limits_lines(&agent.label(), limits, now_ms()));
        }
    }
    for note in &scan.notes {
        eprintln!("note: {note}");
    }
    Ok(())
}

fn heading(report: &UsageReport, days: u32) -> String {
    let period = match (days, report.from.as_deref()) {
        (1, _) => format!("Today ({})", report.to),
        (0, Some(from)) => format!("Since {from}"),
        (0, None) => "All time".to_owned(),
        (n, Some(from)) => format!("Last {n} days ({from} – {})", report.to),
        (n, None) => format!("Last {n} days"),
    };
    if report.session_count == 0 {
        return format!("{period}: no token use recorded.");
    }
    format!(
        "{period}: {} tokens in {}",
        human_count(report.total.total()),
        plural(report.session_count, "session", "sessions"),
    )
}

type Row = (String, TokenTotals, String);

fn rows(report: &UsageReport, sessions: &[yardmaster_agents::Session], by: By) -> Vec<Row> {
    let groups = |list: &[yardmaster_agents::GroupUsage], empty: &str| -> Vec<Row> {
        list.iter()
            .map(|g| {
                let key = if g.key.is_empty() {
                    empty.to_owned()
                } else {
                    g.key.clone()
                };
                (key, g.tokens, g.sessions.to_string())
            })
            .collect()
    };
    match by {
        By::Day => report
            .days
            .iter()
            .rev()
            .map(|d| {
                (
                    format!("{} {}", d.weekday, d.date),
                    d.tokens,
                    d.sessions.to_string(),
                )
            })
            .collect(),
        By::Agent => groups(&report.agents, "unknown"),
        By::Project => groups(&report.projects, "(no folder)"),
        By::Model => groups(&report.models, "(not recorded)"),
        By::Provider => groups(&report.providers, "(unknown)"),
        By::Session => report
            .sessions
            .iter()
            .map(|u| {
                let s = sessions.get(u.index);
                let project = s
                    .and_then(|s| s.cwd.as_deref())
                    .and_then(std::path::Path::file_name)
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let title = match s {
                    Some(s) if yardmaster_agents::cursor_usage::is_account(s) => {
                        "Cursor account (cursor.com)".to_owned()
                    }
                    Some(s) if yardmaster_agents::ledger::is_recorded_only(s) => {
                        "(transcript deleted)".to_owned()
                    }
                    _ => s
                        .and_then(|s| s.title.as_deref().or(s.first_prompt.as_deref()))
                        .map(|t| truncate(&yardmaster_core::redact::strip_control(t), 40))
                        .unwrap_or_default(),
                };
                let short: String = u.id.chars().take(8).collect();
                let label = [short, project, title]
                    .into_iter()
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join("  ");
                (label, u.tokens, u.agent.label())
            })
            .collect(),
    }
}

fn token_row(label: String, t: &TokenTotals, sessions: &str) -> Vec<Cell> {
    let count = |n: u64| {
        if n == 0 {
            "–".to_owned()
        } else {
            human_count(n)
        }
    };
    vec![
        Cell::new(label),
        Cell::new(count(t.total())),
        Cell::new(count(t.input)),
        Cell::new(count(t.output)),
        Cell::new(count(t.cache_read)),
        Cell::new(count(t.cache_write)),
        Cell::new(if sessions == "0" { "–" } else { sessions }),
    ]
}

fn right_align(table: &mut Table) {
    for i in 1..=6 {
        if let Some(column) = table.column_mut(i) {
            column.set_cell_alignment(CellAlignment::Right);
        }
    }
}

/// One tool's limits over several short lines (so they fit 80 columns):
///
/// ```text
/// Codex limits (plus plan, as of Sat 3 Oct 14:05)
///   5-hour           12% used  resets 16:00
///   weekly (Sonnet)   4% used  resets Thu 5 Nov
///   1 free reset, soonest expires Mon 7 Dec
/// ```
///
/// A window past its reset reads 0 %: any use since would have brought a newer reading.
pub(crate) fn limits_lines(agent: &str, limits: &RateLimits, now_ms: u64) -> String {
    let plan = limits
        .plan
        .as_deref()
        .map(|p| format!("{} plan, ", yardmaster_core::redact::strip_control(p)))
        .unwrap_or_default();
    let mut out = format!(
        "{agent} limits ({plan}as of {})",
        local_format(limits.at_ms, "%a %-d %b %H:%M")
    );
    let labels: Vec<String> = limits
        .windows
        .iter()
        .map(|w| {
            let scope = w
                .scope
                .as_deref()
                .map(|s| format!(" ({})", yardmaster_core::redact::strip_control(s)))
                .unwrap_or_default();
            format!("{}{scope}", window_label(w.window_minutes))
        })
        .collect();
    let width = labels.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    for (w, label) in limits.windows.iter().zip(&labels) {
        let reset = match w.resets_at_ms {
            Some(at) if at <= now_ms => format!("  reset {}", when(at, now_ms)),
            Some(at) => format!("  resets {}", when(at, now_ms)),
            None => String::new(),
        };
        let _ = write!(
            out,
            "\n  {label:<width$}  {:>3.0}% used{reset}",
            w.used_at(now_ms)
        );
    }
    if let Some(r) = limits.resets.as_ref() {
        let expiry = r
            .next_expiry_ms
            .map(|at| format!(", soonest expires {}", when(at, now_ms)))
            .unwrap_or_default();
        let _ = write!(
            out,
            "\n  {}{expiry}",
            plural(r.available as usize, "free reset", "free resets")
        );
    }
    out
}

/// `16:00` within a day of now, else `Thu 5 Nov`.
fn when(at_ms: u64, now_ms: u64) -> String {
    if at_ms.abs_diff(now_ms) < 24 * 3_600_000 {
        local_format(at_ms, "%H:%M")
    } else {
        local_format(at_ms, "%a %-d %b")
    }
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// `yardmaster limits <what>`.
#[derive(Subcommand)]
pub(crate) enum LimitsAction {
    /// Keep Claude Code's plan limits from its status line input
    ///
    /// Claude Code hands its statusLine command a JSON line on stdin; this keeps the
    /// limit numbers from it and nothing else (prints nothing unless --print). Add
    /// `printf '%s' "$input" | yardmaster limits relay` to your statusLine script
    /// (after `input=$(cat)`), or let `--install` set it up: a dry run with a diff
    /// first, then --yes edits `statusLine.command` in Claude Code's user
    /// settings.json (backup kept, your own command kept inside and restored by
    /// `--uninstall`).
    Relay {
        /// Print a short line (`5h 13% · 7d 12%`) for a statusLine with nothing else
        #[arg(long, conflicts_with_all = ["install", "uninstall"])]
        print: bool,
        /// Show (and with --yes make) the status line change that feeds this relay
        #[arg(long, conflicts_with = "uninstall")]
        install: bool,
        /// Show (and with --yes make) the change that takes the relay out again
        #[arg(long)]
        uninstall: bool,
        /// With --install or --uninstall: make the change instead of only showing it
        #[arg(long)]
        yes: bool,
    },
    /// Pick where Claude Code's limits are read from
    ///
    /// Without --source, prints the current choice. `web` needs a claude.ai session key
    /// saved in the app's Settings; this command never takes a secret.
    Claude {
        /// auto (OAuth, then CLI, then web), oauth, cli, web, or off (status line only)
        #[arg(long, value_enum)]
        source: Option<ClaudeSource>,
    },
    /// Ask for Gemini's quota now
    ///
    /// Asks the Gemini app's local agent server (on 127.0.0.1, while the app runs) and,
    /// with --web, gemini.google.com with the cookie saved in the app's Settings. With
    /// --cli, runs the `agy` CLI inside the Gemini app (`agy -p /usage`) when the app is
    /// closed; agy needs its own sign-in once. The reading is kept for `limits` and the
    /// app.
    Gemini {
        /// Also ask gemini.google.com (needs a cookie saved in Settings → Limits)
        #[arg(long)]
        web: bool,
        /// Only ask gemini.google.com, not the local app
        #[arg(long, conflicts_with_all = ["web", "cli"])]
        web_only: bool,
        /// Run agy when the Gemini app is not running
        #[arg(long)]
        cli: bool,
    },
}

/// Where Claude Code's limits come from; the app's Settings → Limits has the same five.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum ClaudeSource {
    Auto,
    Oauth,
    Cli,
    Web,
    Off,
}

impl ClaudeSource {
    fn setting(self) -> ClaudeLimitsSource {
        match self {
            Self::Auto => ClaudeLimitsSource::Auto,
            Self::Oauth => ClaudeLimitsSource::Oauth,
            Self::Cli => ClaudeLimitsSource::Cli,
            Self::Web => ClaudeLimitsSource::Web,
            Self::Off => ClaudeLimitsSource::Off,
        }
    }
}

/// `yardmaster limits ...`.
#[allow(clippy::needless_pass_by_value)] // the parsed command is consumed by dispatch
pub(crate) fn limits_command(json: bool, action: Option<LimitsAction>) -> anyhow::Result<()> {
    match action {
        None => limits(json),
        Some(LimitsAction::Relay {
            print,
            install,
            uninstall,
            yes,
        }) => {
            if install || uninstall {
                let direction = if install {
                    super::relay::Direction::Install
                } else {
                    super::relay::Direction::Uninstall
                };
                return super::relay::run(json, direction, yes);
            }
            if yes {
                anyhow::bail!("--yes goes with --install or --uninstall");
            }
            relay(print)
        }
        Some(LimitsAction::Claude { source }) => claude_source(json, source),
        Some(LimitsAction::Gemini { web, web_only, cli }) => gemini(json, web, web_only, cli),
    }
}

/// Show or set `claude_limits_source` (the same setting the app's Settings changes).
fn claude_source(json: bool, source: Option<ClaudeSource>) -> anyhow::Result<()> {
    let mut config = Config::load()?;
    let current = settings::get_from(&config.app, "claude_limits_source")?;
    let name = current.as_str().unwrap_or("auto").to_owned();
    let Some(source) = source else {
        if json {
            println!("{}", serde_json::json!({ "claude_limits_source": name }));
        } else {
            println!("Claude Code limits are read from: {name}");
        }
        return Ok(());
    };
    let before = config.app.claude_limits_source;
    config.app.claude_limits_source = source.setting();
    if config.app.claude_limits_source != before {
        config.save()?;
    }
    let now = settings::get_from(&config.app, "claude_limits_source")?;
    let now = now.as_str().unwrap_or("auto");
    if json {
        println!(
            "{}",
            serde_json::json!({ "claude_limits_source": now, "previous": name })
        );
    } else if now == name {
        println!("Claude Code limits are already read from: {now}");
    } else {
        println!("Claude Code limits are now read from: {now} (was {name})");
    }
    Ok(())
}

/// `yardmaster limits`: every tool's plan limits kept on this machine, without a
/// session scan.
pub fn limits(json: bool) -> anyhow::Result<()> {
    let codex = yardmaster_agents::ConfigRoots::detect().and_then(|r| r.codex);
    let data = yardmaster_core::config::data_dir();
    let all = yardmaster_agents::all_limits(codex.as_deref(), data.as_deref());
    if json {
        println!("{}", serde_json::to_string_pretty(&all)?);
        return Ok(());
    }
    let now = now_ms();
    for agent in [Agent::ClaudeCode, Agent::Codex] {
        match all.iter().find(|l| l.agent == agent) {
            Some(AgentLimits { limits, .. }) => {
                println!("{}", limits_lines(&agent.label(), limits, now));
            }
            None if agent == Agent::ClaudeCode => println!(
                "Claude Code: no reading yet. `yardmaster limits relay --install` sets up the\n  status line relay; `yardmaster limits claude` shows the other sources."
            ),
            None => println!(
                "Codex: no limits found (no recent rollout under ~/.codex/sessions)."
            ),
        }
    }
    if let Some(cursor) = all.iter().find(|l| l.agent == Agent::Cursor) {
        // Asked of cursor.com only when the app's Settings turn it on.
        println!("{}", limits_lines("Cursor", &cursor.limits, now));
    }
    match all.iter().find(|l| l.agent == Agent::GeminiCli) {
        Some(gemini) => println!("{}", limits_lines("Gemini", &gemini.limits, now)),
        None => println!(
            "Gemini: no reading yet. Run `yardmaster limits gemini` while the Gemini app\n  is open, or turn it on in the app's Settings."
        ),
    }
    println!("OpenCode, Pi, Qwen Code, Kimi Code, and Copilot CLI keep no limits on disk.");
    Ok(())
}

/// `yardmaster limits gemini`: ask the sources now and print the reading, or why
/// there is none.
#[allow(clippy::fn_params_excessive_bools)] // one per command-line flag
pub fn gemini(json: bool, web: bool, web_only: bool, cli: bool) -> anyhow::Result<()> {
    use yardmaster_agents::gemini_limits::{hub_dir, GeminiLimitsFetcher, GeminiRequest};
    let data_dir =
        yardmaster_core::config::data_dir().ok_or_else(|| anyhow::anyhow!("no data directory"))?;
    let request = GeminiRequest {
        local: !web_only,
        web: web || web_only,
        data_dir,
        hub_dir: yardmaster_agents::paths::antigravity_root().map(|r| hub_dir(&r)),
        now_ms: now_ms(),
        cli,
        agy: yardmaster_agents::paths::home()
            .and_then(|h| yardmaster_agents::gemini_agy::find_agy(&h)),
    };
    let report = GeminiLimitsFetcher::new().fetch(&request);
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    for (name, error) in [
        ("Gemini app", &report.local_error),
        ("gemini.google.com", &report.web_error),
        ("agy CLI", &report.cli_error),
    ] {
        if let Some(why) = error {
            eprintln!("{name}: {why}");
        }
    }
    match &report.reading {
        Some(limits) => println!("{}", limits_lines("Gemini", limits, now_ms())),
        None => println!("Gemini: no reading."),
    }
    Ok(())
}

/// `yardmaster limits relay`: silent unless `print`, so it can sit in a statusLine
/// pipeline; with `print`, the short line even when this input held no limits (the
/// last reading, when there is one).
pub fn relay(print: bool) -> anyhow::Result<()> {
    let dir =
        yardmaster_core::config::data_dir().ok_or_else(|| anyhow::anyhow!("no data directory"))?;
    let fresh = yardmaster_agents::relay_claude(std::io::stdin().lock(), &dir, now_ms())?;
    if print {
        if let Some(limits) = fresh.or_else(|| yardmaster_agents::claude_limits(&dir)) {
            println!(
                "{}",
                yardmaster_agents::quota::short_line(&limits, now_ms())
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use yardmaster_agents::RateWindow;

    fn reading() -> RateLimits {
        RateLimits {
            at_ms: 1_000,
            plan: None,
            windows: vec![
                RateWindow {
                    used_percent: 13.4,
                    window_minutes: Some(300),
                    resets_at_ms: Some(5_000),
                    scope: None,
                },
                RateWindow {
                    used_percent: 12.0,
                    window_minutes: Some(10080),
                    resets_at_ms: Some(9_000_000_000),
                    scope: None,
                },
            ],
            source: None,
            resets: None,
        }
    }

    #[test]
    fn limits_take_one_line_per_window() {
        let text = limits_lines("Claude Code", &reading(), 6_000);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "{text}");
        assert!(lines[0].starts_with("Claude Code limits (as of "), "{text}");
        assert!(
            lines[1].contains("5-hour") && lines[1].contains("  0% used  reset "),
            "{text}"
        );
        assert!(
            lines[2].contains("weekly") && lines[2].contains(" 12% used  resets "),
            "{text}"
        );
        assert!(text.lines().all(|l| l.chars().count() < 80), "{text}");
    }

    #[test]
    fn scoped_windows_and_free_resets_have_their_own_lines() {
        let mut r = reading();
        r.windows[1].scope = Some("Sonnet".to_owned());
        r.resets = Some(yardmaster_agents::ResetCredits {
            available: 1,
            next_expiry_ms: None,
            expiring: 0,
        });
        let text = limits_lines("Claude Code", &r, 6_000);
        assert!(text.contains("weekly (Sonnet)"), "{text}");
        assert!(text.ends_with("\n  1 free reset"), "{text}");
    }

    #[test]
    fn empty_counts_read_as_dashes() {
        let row = token_row("Mon".to_owned(), &TokenTotals::default(), "0");
        assert!(row.iter().skip(1).all(|c| c.content() == "–"));
    }

    #[test]
    fn the_source_names_map_to_the_setting() {
        assert_eq!(ClaudeSource::Cli.setting(), ClaudeLimitsSource::Cli);
        assert_eq!(ClaudeSource::Off.setting(), ClaudeLimitsSource::Off);
    }
}
