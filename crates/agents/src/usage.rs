//! Usage: tokens per local day, agent, project, model, and session, from the
//! [`UsageSlot`](crate::model::UsageSlot)s the adapters record while scanning, plus the
//! newest Codex rate-limit snapshot. Tokens only: the opt-in price estimates are
//! [`crate::pricing`], computed from the same slots when a view is built.
//!
//! Slots are 15 minutes of UTC, so each falls inside one local day in every time zone
//! and days are exact without re-reading transcripts. Nothing here reads files or calls
//! the network: Claude Code's plan limits are not on disk, Codex's are in its rollouts.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Days, Local, NaiveDate, NaiveTime, TimeZone};
use serde::Serialize;
use yardmaster_core::Agent;

use crate::model::{RateLimits, Session, TokenTotals};

/// What a usage report covers.
#[derive(Debug, Clone, Default)]
pub struct UsageOptions {
    /// Local calendar days to cover, today included (1 = today, 7 = this week so far
    /// and the six days before); 0 covers everything on disk.
    pub days: u32,
    /// Only this agent's sessions (Gemini CLI and Antigravity count as one, see
    /// [`usage_agent`]).
    pub agent: Option<Agent>,
    /// Only sessions that ran in this folder or below it.
    pub project: Option<PathBuf>,
}

/// Tokens in a period, broken down several ways.
#[derive(Debug, Clone, Serialize)]
pub struct UsageReport {
    /// First local day covered (`YYYY-MM-DD`); none when nothing is covered.
    pub from: Option<String>,
    /// Today, local (`YYYY-MM-DD`).
    pub to: String,
    /// Every token in the period.
    pub total: TokenTotals,
    /// Sessions with any use in the period.
    pub session_count: usize,
    /// One entry per local day, oldest first; every day of the period when `days` is
    /// set, otherwise only days with use.
    pub days: Vec<DayUsage>,
    /// Per agent, largest first.
    pub agents: Vec<GroupUsage>,
    /// Per working folder, largest first; an empty key is "no folder recorded".
    pub projects: Vec<GroupUsage>,
    /// Per model, largest first; an empty key is "model not recorded".
    pub models: Vec<GroupUsage>,
    /// Per model provider ([`provider_of`]), largest first; an empty key is "provider
    /// not known". DeepSeek, Kimi, or Qwen used through any agent land here.
    pub providers: Vec<GroupUsage>,
    /// Per session, largest first.
    pub sessions: Vec<SessionUsage>,
    /// The newest Codex rate-limit snapshot, whatever its age (`at_ms` says when).
    /// None when Codex is filtered out or never reported one.
    pub rate_limits: Option<RateLimits>,
    /// Agents with sessions in the period that record no token counts on disk at all
    /// (Cursor), in [`vendor_order`]; their use is missing from every number above.
    pub untracked: Vec<UntrackedAgent>,
}

/// An agent that was used in the period but keeps no token counts on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UntrackedAgent {
    /// Which agent.
    pub agent: Agent,
    /// Its label.
    pub label: String,
    /// Its sessions with activity in the period.
    pub sessions: usize,
}

/// Tokens on one local day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DayUsage {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// `Mon` … `Sun`.
    pub weekday: String,
    /// Tokens that day.
    pub tokens: TokenTotals,
    /// Sessions with use that day.
    pub sessions: usize,
    /// The same tokens per agent, in [`vendor_order`].
    pub agents: Vec<AgentTokens>,
}

/// Tokens of one agent, folder, or model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GroupUsage {
    /// Agent label, folder path, or model name.
    pub key: String,
    /// Tokens in the period.
    pub tokens: TokenTotals,
    /// Sessions that contributed.
    pub sessions: usize,
    /// The same tokens per agent, in [`vendor_order`].
    pub agents: Vec<AgentTokens>,
}

/// One agent's share of a day, folder, or model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentTokens {
    /// Which agent.
    pub agent: Agent,
    /// Its tokens.
    pub tokens: TokenTotals,
}

/// The company behind a model, from its id: `claude-…` is Anthropic, `deepseek-…`
/// DeepSeek, `kimi-…` Moonshot AI, `qwen…` Alibaba (Qwen), and so on. Router prefixes
/// (`openrouter/deepseek/deepseek-v4`, `us.anthropic.claude-…`) are looked through.
/// `None` when the id names no known family.
#[must_use]
pub fn provider_of(model: &str) -> Option<&'static str> {
    let id = model.trim().to_ascii_lowercase();
    let id = id.rsplit('/').next().unwrap_or(&id);
    let has = |words: &[&str]| words.iter().any(|w| id.contains(w));
    let o_series = ["o1", "o3", "o4"].iter().any(|p| {
        id.strip_prefix(p)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
    });
    let provider = if has(&["claude"]) {
        "Anthropic"
    } else if has(&["gpt", "codex", "davinci"]) || o_series {
        "OpenAI"
    } else if has(&["gemini", "gemma"]) {
        "Google"
    } else if has(&["deepseek"]) {
        "DeepSeek"
    } else if has(&["kimi", "moonshot"]) {
        "Moonshot AI"
    } else if has(&["qwen", "qwq"]) {
        "Alibaba (Qwen)"
    } else if has(&["glm", "zhipu"]) {
        "Zhipu AI (GLM)"
    } else if has(&["minimax", "abab"]) {
        "MiniMax"
    } else if has(&["grok"]) {
        "xAI"
    } else if has(&["mistral", "codestral", "devstral", "magistral"]) {
        "Mistral AI"
    } else if id.starts_with("llama") || has(&["-llama", "codellama"]) {
        "Meta"
    } else {
        return None;
    };
    Some(provider)
}

/// Fixed order for charts and legends: Claude Code, Codex, Gemini CLI, OpenCode,
/// Cursor, Antigravity, Pi, Qwen Code, Kimi Code, then every other agent by label. A colour follows the agent, never its rank.
#[must_use]
pub fn vendor_order(a: &Agent, b: &Agent) -> std::cmp::Ordering {
    fn rank(a: &Agent) -> u8 {
        match a {
            Agent::ClaudeCode => 0,
            Agent::Codex => 1,
            Agent::GeminiCli => 2,
            Agent::OpenCode => 3,
            Agent::Cursor => 4,
            Agent::Antigravity => 5,
            Agent::Pi => 6,
            Agent::QwenCode => 7,
            Agent::KimiCode => 8,
            _ => 9,
        }
    }
    rank(a)
        .cmp(&rank(b))
        .then_with(|| a.label().cmp(&b.label()))
}

/// Tokens of one session in the period.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionUsage {
    /// Position in the sessions passed to [`usage`].
    pub index: usize,
    /// Which agent.
    pub agent: Agent,
    /// Vendor session id.
    pub id: String,
    /// Working directory, when recorded.
    pub cwd: Option<PathBuf>,
    /// Tokens in the period.
    pub tokens: TokenTotals,
    /// Latest use in the period, milliseconds since the Unix epoch.
    pub last_ms: u64,
}

/// Parse an RFC 3339 timestamp (`2026-10-03T09:12:44.120Z`) to milliseconds since the
/// Unix epoch. None for anything else, including times before 1970.
#[must_use]
pub fn rfc3339_ms(ts: &str) -> Option<u64> {
    let at = DateTime::parse_from_rfc3339(ts).ok()?;
    u64::try_from(at.timestamp_millis()).ok()
}

/// Milliseconds since the Unix epoch as RFC 3339 in UTC (`2026-10-03T09:12:44.120Z`).
#[must_use]
pub fn ms_rfc3339(ms: u64) -> String {
    i64::try_from(ms)
        .ok()
        .and_then(DateTime::from_timestamp_millis)
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_default()
}

/// Usage of `sessions` in the user's time zone, up to now.
#[must_use]
pub fn usage(sessions: &[Session], options: &UsageOptions) -> UsageReport {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    usage_in(sessions, options, now_ms, &Local)
}

/// [`usage`] for a given time zone and "now"; pure, for tests and other zones.
#[must_use]
pub fn usage_in<Tz: TimeZone>(
    sessions: &[Session],
    options: &UsageOptions,
    now_ms: u64,
    tz: &Tz,
) -> UsageReport {
    let today = local_date(tz, now_ms).unwrap_or_default();
    let first_day = match options.days {
        0 => None,
        n => today.checked_sub_days(Days::new(u64::from(n - 1))),
    };
    let mut total = TokenTotals::default();
    let mut days: BTreeMap<NaiveDate, Acc> = BTreeMap::new();
    let mut agents: Groups = HashMap::new();
    let mut projects: Groups = HashMap::new();
    let mut models: Groups = HashMap::new();
    let mut providers: Groups = HashMap::new();
    let mut per_session = Vec::new();
    let mut rate_limits: Option<&RateLimits> = None;

    for (index, s) in sessions.iter().enumerate() {
        if !selected(s, options) {
            continue;
        }
        let group = usage_agent(&s.agent);
        if let Some(r) = &s.rate_limits {
            if rate_limits.is_none_or(|best| r.at_ms > best.at_ms) {
                rate_limits = Some(r);
            }
        }
        let mut tokens = TokenTotals::default();
        let mut last_ms = 0;
        for slot in &s.usage {
            let Some(date) = local_date(tz, slot.start_ms) else {
                continue;
            };
            if first_day.is_some_and(|first| date < first) || date > today {
                continue;
            }
            tokens.add(&slot.tokens);
            last_ms = last_ms.max(slot.start_ms);
            days.entry(date)
                .or_default()
                .add(&group, &slot.tokens, index);
            add(
                &mut models,
                slot.model.clone().unwrap_or_default(),
                &group,
                &slot.tokens,
                index,
            );
            add(
                &mut providers,
                slot.model
                    .as_deref()
                    .and_then(provider_of)
                    .unwrap_or_default()
                    .to_owned(),
                &group,
                &slot.tokens,
                index,
            );
        }
        if tokens.total() == 0 {
            continue;
        }
        total.add(&tokens);
        add(&mut agents, usage_label(&group), &group, &tokens, index);
        let folder = s.cwd.as_deref().map(|c| c.display().to_string());
        add(
            &mut projects,
            folder.unwrap_or_default(),
            &group,
            &tokens,
            index,
        );
        per_session.push(SessionUsage {
            index,
            agent: s.agent.clone(),
            id: s.id.clone(),
            cwd: s.cwd.clone(),
            tokens,
            last_ms,
        });
    }

    fill_days(&mut days, first_day, today);
    per_session.sort_by(|a, b| {
        b.tokens
            .total()
            .cmp(&a.tokens.total())
            .then_with(|| b.last_ms.cmp(&a.last_ms))
    });
    let from = first_day.or_else(|| days.keys().next().copied());
    UsageReport {
        from: from.map(|d| d.to_string()),
        to: today.to_string(),
        total,
        session_count: per_session.len(),
        days: day_list(days),
        agents: ranked(agents),
        projects: ranked(projects),
        models: ranked(models),
        providers: ranked(providers),
        sessions: per_session,
        rate_limits: rate_limits.cloned(),
        untracked: untracked(sessions, options, first_day, today, tz),
    }
}

/// Agents none of whose sessions on disk has a token slot, with their selected sessions
/// active between `first_day` (none: no lower bound) and `today`.
pub(crate) fn untracked<Tz: TimeZone>(
    sessions: &[Session],
    options: &UsageOptions,
    first_day: Option<NaiveDate>,
    today: NaiveDate,
    tz: &Tz,
) -> Vec<UntrackedAgent> {
    // Per agent: whether any session records tokens, and the selected active ones.
    let mut seen: HashMap<&Agent, (bool, usize)> = HashMap::new();
    for s in sessions {
        let entry = seen.entry(&s.agent).or_default();
        entry.0 |= !s.usage.is_empty();
        if selected(s, options)
            && last_date(s, tz)
                .is_some_and(|d| d <= today && first_day.is_none_or(|first| d >= first))
        {
            entry.1 += 1;
        }
    }
    let mut list: Vec<UntrackedAgent> = seen
        .into_iter()
        .filter(|(_, (recorded, active))| !recorded && *active > 0)
        .map(|(agent, (_, sessions))| UntrackedAgent {
            agent: agent.clone(),
            label: agent.label(),
            sessions,
        })
        .collect();
    list.sort_by(|a, b| vendor_order(&a.agent, &b.agent));
    list
}

/// The days in order, as reported.
fn day_list(days: BTreeMap<NaiveDate, Acc>) -> Vec<DayUsage> {
    days.into_iter()
        .map(|(date, acc)| DayUsage {
            date: date.to_string(),
            weekday: date.format("%a").to_string(),
            tokens: acc.tokens,
            sessions: acc.sessions.len(),
            agents: acc.per_agent(),
        })
        .collect()
}

/// An empty entry for every day from `first` to `today` without use, so the chart has
/// no gaps; nothing when the period has no first day (everything on disk).
fn fill_days(days: &mut BTreeMap<NaiveDate, Acc>, first: Option<NaiveDate>, today: NaiveDate) {
    let Some(mut date) = first else {
        return;
    };
    while date <= today {
        days.entry(date).or_default();
        match date.succ_opt() {
            Some(next) => date = next,
            None => break,
        }
    }
}

/// Milliseconds at the start of local `date` (`YYYY-MM-DD`), for labels such as "since
/// Monday". None for a date that does not parse.
#[must_use]
pub fn day_start_ms<Tz: TimeZone>(tz: &Tz, date: &str) -> Option<u64> {
    let date: NaiveDate = date.parse().ok()?;
    let midnight = date.and_time(NaiveTime::MIN);
    // Where midnight is skipped by a DST change, the day starts an hour later.
    let start = tz.from_local_datetime(&midnight).earliest().or_else(|| {
        let later = midnight.checked_add_signed(chrono::TimeDelta::hours(1))?;
        tz.from_local_datetime(&later).earliest()
    })?;
    u64::try_from(start.timestamp_millis()).ok()
}

/// Start of the local day that contains `now_ms`, in ms since the Unix epoch (the day
/// starts an hour later where a DST change skips midnight). `now_ms` itself for a time
/// chrono cannot represent.
#[must_use]
pub fn day_start_containing_ms<Tz: TimeZone>(tz: &Tz, now_ms: u64) -> u64 {
    i64::try_from(now_ms)
        .ok()
        .and_then(|ms| tz.timestamp_millis_opt(ms).single())
        .and_then(|t| day_start_ms(tz, &t.date_naive().to_string()))
        .unwrap_or(now_ms)
}

/// Start of today in the user's time zone ([`day_start_containing_ms`] for `Local`).
#[must_use]
pub fn local_day_start_ms(now_ms: u64) -> u64 {
    day_start_containing_ms(&Local, now_ms)
}

/// `ms` in the user's time zone, formatted with a `strftime` pattern such as
/// `%a %-d %b %H:%M`. Empty for a time chrono cannot represent.
#[must_use]
pub fn local_format(ms: u64, pattern: &str) -> String {
    i64::try_from(ms)
        .ok()
        .and_then(|ms| Local.timestamp_millis_opt(ms).single())
        .map(|t| t.format(pattern).to_string())
        .unwrap_or_default()
}

/// A rate-limit window by its length: `5-hour`, `daily`, `weekly`, `30-day`.
#[must_use]
pub fn window_label(minutes: Option<u64>) -> String {
    const DAY: u64 = 24 * 60;
    match minutes {
        None | Some(0) => "usage".to_owned(),
        Some(DAY) => "daily".to_owned(),
        Some(m) if m == 7 * DAY => "weekly".to_owned(),
        // A billing month (Cursor): 28 to 31 days, give or take a few hours.
        Some(m) if (27 * DAY + 12 * 60..=31 * DAY + 12 * 60).contains(&m) => "monthly".to_owned(),
        Some(m) if m % DAY == 0 => format!("{}-day", m / DAY),
        Some(m) if m % 60 == 0 => format!("{}-hour", m / 60),
        Some(m) => format!("{m}-minute"),
    }
}

/// Tokens, the sessions they came from, and the same tokens per agent.
#[derive(Default)]
struct Acc {
    tokens: TokenTotals,
    sessions: HashSet<usize>,
    agents: HashMap<Agent, TokenTotals>,
}

impl Acc {
    fn add(&mut self, agent: &Agent, tokens: &TokenTotals, session: usize) {
        self.tokens.add(tokens);
        self.sessions.insert(session);
        self.agents.entry(agent.clone()).or_default().add(tokens);
    }

    fn per_agent(&self) -> Vec<AgentTokens> {
        let mut out: Vec<AgentTokens> = self
            .agents
            .iter()
            .filter(|(_, t)| t.total() > 0)
            .map(|(agent, tokens)| AgentTokens {
                agent: agent.clone(),
                tokens: *tokens,
            })
            .collect();
        out.sort_by(|a, b| vendor_order(&a.agent, &b.agent));
        out
    }
}

type Groups = HashMap<String, Acc>;

fn add(groups: &mut Groups, key: String, agent: &Agent, tokens: &TokenTotals, session: usize) {
    groups.entry(key).or_default().add(agent, tokens, session);
}

fn ranked(groups: Groups) -> Vec<GroupUsage> {
    let mut out: Vec<GroupUsage> = groups
        .into_iter()
        .filter(|(_, acc)| acc.tokens.total() > 0)
        .map(|(key, acc)| GroupUsage {
            agents: acc.per_agent(),
            key,
            tokens: acc.tokens,
            sessions: acc.sessions.len(),
        })
        .collect();
    out.sort_by(|a, b| {
        b.tokens
            .total()
            .cmp(&a.tokens.total())
            .then_with(|| a.key.cmp(&b.key))
    });
    out
}

/// The agent a session's tokens count under: the Gemini app's Antigravity agent and
/// Gemini CLI draw on one Gemini quota, so their use is one Gemini item, listed under
/// [`Agent::GeminiCli`]. Session lists keep each session's own agent.
#[must_use]
pub fn usage_agent(agent: &Agent) -> Agent {
    match agent {
        Agent::Antigravity => Agent::GeminiCli,
        a => a.clone(),
    }
}

/// The name of a [`usage_agent`] group: "Gemini" for Gemini CLI and the Gemini app
/// together, else the agent's label.
#[must_use]
pub fn usage_label(agent: &Agent) -> String {
    match usage_agent(agent) {
        Agent::GeminiCli => "Gemini".to_owned(),
        a => a.label(),
    }
}

pub(crate) fn selected(s: &Session, options: &UsageOptions) -> bool {
    options
        .agent
        .as_ref()
        .is_none_or(|a| usage_agent(a) == usage_agent(&s.agent))
        && options.project.as_deref().is_none_or(|p| {
            s.cwd
                .as_deref()
                .is_some_and(|c| c.starts_with(p) || same_folder(c, p))
        })
}

fn same_folder(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a.starts_with(b),
        _ => false,
    }
}

/// Local day of a session's latest activity: its last timestamp, else the file's
/// modification time.
fn last_date<Tz: TimeZone>(s: &Session, tz: &Tz) -> Option<NaiveDate> {
    let ms = s
        .last_activity_at
        .as_deref()
        .and_then(rfc3339_ms)
        .or(s.modified_ms)?;
    local_date(tz, ms)
}

pub(crate) fn local_date<Tz: TimeZone>(tz: &Tz, ms: u64) -> Option<NaiveDate> {
    let ms = i64::try_from(ms).ok()?;
    tz.timestamp_millis_opt(ms).single().map(|t| t.date_naive())
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;

    use super::*;
    use crate::model::{RateWindow, SlotSink};

    const HOUR: u64 = 3_600_000;
    /// 2026-10-03T00:00:00Z.
    const OCT_3: u64 = 1_790_985_600_000;

    fn tokens(input: u64) -> TokenTotals {
        TokenTotals {
            input,
            ..TokenTotals::default()
        }
    }

    fn session(agent: Agent, id: &str, cwd: &str, uses: &[(u64, &str, u64)]) -> Session {
        let mut s = Session::new(agent, id.into(), PathBuf::from(id));
        s.cwd = Some(PathBuf::from(cwd));
        let mut sink = SlotSink::default();
        for (at, model, n) in uses {
            sink.add(*at, Some(model), &tokens(*n));
            s.tokens.add(&tokens(*n));
        }
        s.usage = sink.into_slots();
        s
    }

    #[test]
    fn timestamps_parse() {
        assert_eq!(rfc3339_ms("1970-01-01T00:00:01.500Z"), Some(1500));
        assert_eq!(rfc3339_ms("1970-01-01T03:00:01+03:00"), Some(1000));
        assert_eq!(rfc3339_ms("yesterday"), None);
        assert_eq!(rfc3339_ms("1969-12-31T23:59:59Z"), None);
        assert_eq!(ms_rfc3339(1500), "1970-01-01T00:00:01.500Z");
        let now = "2026-10-03T09:12:44.120Z";
        assert_eq!(rfc3339_ms(now).map(ms_rfc3339).as_deref(), Some(now));
    }

    #[test]
    fn days_follow_the_local_zone() {
        let day = 24 * HOUR;
        let base = OCT_3 - OCT_3 % day;
        let sessions = [
            // 22:30 UTC on day 0 is already day 1 in UTC+3.
            session(
                Agent::ClaudeCode,
                "a",
                "/w/app",
                &[(base + 22 * HOUR + HOUR / 2, "opus", 10)],
            ),
            session(
                Agent::Codex,
                "b",
                "/w/api",
                &[(base + day + HOUR, "gpt", 5), (base - 3 * day, "gpt", 100)],
            ),
        ];
        let now = base + day + 12 * HOUR;
        let utc = FixedOffset::east_opt(0).unwrap();
        let plus3 = FixedOffset::east_opt(3 * 3600).unwrap();
        let options = UsageOptions {
            days: 2,
            ..UsageOptions::default()
        };

        let report = usage_in(&sessions, &options, now, &utc);
        assert_eq!(report.days.len(), 2);
        assert_eq!(report.days[1].weekday, "Sun", "2026-10-04");
        assert_eq!(report.days[0].tokens.input, 10);
        assert_eq!(report.days[1].tokens.input, 5);
        assert_eq!(report.total.input, 15, "the old use is outside two days");

        let report = usage_in(&sessions, &options, now, &plus3);
        assert_eq!(report.days[0].tokens.input, 0);
        assert_eq!(report.days[1].tokens.input, 15);
        assert_eq!(report.days[1].sessions, 2);

        let today = usage_in(
            &sessions,
            &UsageOptions {
                days: 1,
                ..options.clone()
            },
            now,
            &plus3,
        );
        assert_eq!(today.days.len(), 1);
        assert_eq!(today.session_count, 2);

        let all = usage_in(&sessions, &UsageOptions::default(), now, &utc);
        assert_eq!(all.total.input, 115);
        assert_eq!(all.days.len(), 3, "only days with use");
        assert_eq!(all.from.as_deref(), Some(all.days[0].date.as_str()));
    }

    #[test]
    fn days_and_groups_split_by_agent_in_vendor_order() {
        let sessions = [
            session(Agent::Codex, "c", "/w/app", &[(OCT_3, "gpt", 20)]),
            session(Agent::GeminiCli, "g", "/w/app", &[(OCT_3, "gemini", 5)]),
            session(Agent::ClaudeCode, "a", "/w/app", &[(OCT_3, "opus", 10)]),
        ];
        let utc = FixedOffset::east_opt(0).unwrap();
        let report = usage_in(&sessions, &UsageOptions::default(), OCT_3 + HOUR, &utc);
        let split = |parts: &[AgentTokens]| -> Vec<(Agent, u64)> {
            parts
                .iter()
                .map(|p| (p.agent.clone(), p.tokens.input))
                .collect()
        };
        assert_eq!(
            split(&report.days[0].agents),
            vec![
                (Agent::ClaudeCode, 10),
                (Agent::Codex, 20),
                (Agent::GeminiCli, 5)
            ]
        );
        assert_eq!(report.projects[0].key, "/w/app");
        assert_eq!(report.projects[0].agents.len(), 3);
        let gpt = report.models.iter().find(|m| m.key == "gpt").unwrap();
        assert_eq!(split(&gpt.agents), vec![(Agent::Codex, 20)]);
        assert_eq!(
            vendor_order(&Agent::OpenCode, &Agent::Aider),
            std::cmp::Ordering::Less
        );
    }

    #[test]
    fn the_gemini_app_and_gemini_cli_are_one_gemini_item() {
        let sessions = [
            session(Agent::GeminiCli, "g", "/w/app", &[(OCT_3, "gemini", 5)]),
            session(Agent::Antigravity, "a", "/w/app", &[(OCT_3, "", 7)]),
            session(Agent::Codex, "c", "/w/app", &[(OCT_3, "gpt", 20)]),
        ];
        let utc = FixedOffset::east_opt(0).unwrap();
        let report = usage_in(&sessions, &UsageOptions::default(), OCT_3 + HOUR, &utc);
        let gemini = report.agents.iter().find(|a| a.key == "Gemini").unwrap();
        assert_eq!((gemini.tokens.input, gemini.sessions), (12, 2));
        assert!(report.agents.iter().all(|a| a.key != "Antigravity"));
        assert_eq!(
            report.days[0]
                .agents
                .iter()
                .map(|p| p.agent.clone())
                .collect::<Vec<_>>(),
            [Agent::Codex, Agent::GeminiCli]
        );
        // Each session keeps its own agent; either filter picks both.
        assert!(report
            .sessions
            .iter()
            .any(|s| s.agent == Agent::Antigravity));
        for agent in [Agent::GeminiCli, Agent::Antigravity] {
            let only = UsageOptions {
                agent: Some(agent),
                ..UsageOptions::default()
            };
            let r = usage_in(&sessions, &only, OCT_3 + HOUR, &utc);
            assert_eq!(r.total.input, 12);
        }
        assert_eq!(usage_label(&Agent::Antigravity), "Gemini");
        assert_eq!(usage_label(&Agent::Codex), "Codex");
    }

    #[test]
    fn groups_rank_and_filter() {
        let sessions = [
            session(
                Agent::ClaudeCode,
                "a",
                "/w/app",
                &[(OCT_3, "opus", 10), (OCT_3 + HOUR, "haiku", 1)],
            ),
            session(Agent::ClaudeCode, "b", "/w/app/web", &[(OCT_3, "opus", 30)]),
            session(Agent::Codex, "c", "/w/api", &[(OCT_3, "gpt", 20)]),
        ];
        let utc = FixedOffset::east_opt(0).unwrap();
        let now = OCT_3 + 2 * HOUR;
        let report = usage_in(&sessions, &UsageOptions::default(), now, &utc);
        assert_eq!(report.agents[0].key, "Claude Code");
        assert_eq!(report.agents[0].tokens.input, 41);
        assert_eq!(report.agents[0].sessions, 2);
        assert_eq!(report.models[0].key, "opus");
        assert_eq!(report.models[0].sessions, 2);
        assert_eq!(report.projects[0].key, "/w/app/web");
        assert_eq!(report.sessions[0].id, "b");
        assert_eq!(report.sessions[2].index, 0);

        let app = UsageOptions {
            project: Some(PathBuf::from("/w/app")),
            ..UsageOptions::default()
        };
        assert_eq!(usage_in(&sessions, &app, now, &utc).total.input, 41);
        let codex = UsageOptions {
            agent: Some(Agent::Codex),
            ..UsageOptions::default()
        };
        assert_eq!(usage_in(&sessions, &codex, now, &utc).session_count, 1);
    }

    #[test]
    fn newest_rate_limits_win() {
        let limits = |at_ms: u64, used: f64| RateLimits {
            at_ms,
            plan: None,
            windows: vec![RateWindow {
                used_percent: used,
                window_minutes: Some(300),
                resets_at_ms: None,
                scope: None,
            }],
            source: None,
            resets: None,
        };
        let mut a = session(Agent::Codex, "a", "/w", &[]);
        a.rate_limits = Some(limits(5, 10.0));
        let mut b = session(Agent::Codex, "b", "/w", &[]);
        b.rate_limits = Some(limits(9, 60.0));
        let utc = FixedOffset::east_opt(0).unwrap();
        let report = usage_in(&[a, b], &UsageOptions::default(), OCT_3, &utc);
        assert_eq!(report.rate_limits.map(|r| r.at_ms), Some(9));
        assert_eq!(report.session_count, 0, "limits alone are not use");
    }

    #[test]
    fn windows_are_named() {
        assert_eq!(window_label(Some(300)), "5-hour");
        assert_eq!(window_label(Some(1440)), "daily");
        assert_eq!(window_label(Some(10080)), "weekly");
        assert_eq!(window_label(Some(43200)), "monthly");
        assert_eq!(window_label(Some(31 * 1440)), "monthly");
        assert_eq!(window_label(Some(14 * 1440)), "14-day");
        assert_eq!(window_label(Some(90)), "90-minute");
        assert_eq!(window_label(None), "usage");
    }

    #[test]
    fn day_starts_respect_the_zone() {
        let plus3 = FixedOffset::east_opt(3 * 3600).unwrap();
        assert_eq!(day_start_ms(&plus3, "1970-01-02"), Some(21 * HOUR));
        assert_eq!(day_start_ms(&plus3, "not a date"), None);
    }

    #[test]
    fn day_start_containing_a_time() {
        let plus3 = FixedOffset::east_opt(3 * 3600).unwrap();
        // 1970-01-02 00:00 +03:00 is 21 h; 05:00 local the same day is 26 h.
        assert_eq!(day_start_containing_ms(&plus3, 26 * HOUR), 21 * HOUR);
        assert_eq!(day_start_containing_ms(&plus3, 21 * HOUR), 21 * HOUR);
        let now = 1_800_000_000_000;
        let start = local_day_start_ms(now);
        assert!(start <= now && now - start < 25 * HOUR);
    }

    #[test]
    fn providers_from_model_ids() {
        for (model, provider) in [
            ("claude-opus-4-5", Some("Anthropic")),
            ("us.anthropic.claude-sonnet-4", Some("Anthropic")),
            ("gpt-5.1-codex", Some("OpenAI")),
            ("o3", Some("OpenAI")),
            ("o4-mini", Some("OpenAI")),
            ("gemini-3-pro", Some("Google")),
            ("deepseek-v4", Some("DeepSeek")),
            ("openrouter/deepseek/deepseek-chat", Some("DeepSeek")),
            ("kimi-k2.5", Some("Moonshot AI")),
            ("qwen3-coder-plus", Some("Alibaba (Qwen)")),
            ("glm-4.6", Some("Zhipu AI (GLM)")),
            ("MiniMax-M2", Some("MiniMax")),
            ("<synthetic>", None),
            ("ollama", None),
            ("", None),
        ] {
            assert_eq!(provider_of(model), provider, "{model}");
        }
    }

    #[test]
    fn agents_that_keep_no_tokens_are_listed_when_used_in_the_period() {
        let utc = FixedOffset::east_opt(0).unwrap();
        let now = OCT_3 + 12 * HOUR;
        let quiet = |agent: Agent, id: &str, at_ms: u64| {
            let mut s = session(agent, id, "/w/app", &[]);
            s.modified_ms = Some(at_ms);
            s
        };
        let sessions = vec![
            session(
                Agent::ClaudeCode,
                "c1",
                "/w/app",
                &[(OCT_3 + HOUR, "claude-x", 10)],
            ),
            // A Claude Code session without tokens: Claude Code records them elsewhere.
            quiet(Agent::ClaudeCode, "c2", OCT_3 + HOUR),
            quiet(Agent::Cursor, "u1", OCT_3 + HOUR),
            quiet(Agent::Cursor, "u2", OCT_3 + 2 * HOUR),
            // Ten days earlier: outside a 7-day period.
            quiet(Agent::Cursor, "u3", OCT_3 - 240 * HOUR),
        ];
        let week = UsageOptions {
            days: 7,
            ..UsageOptions::default()
        };
        let report = usage_in(&sessions, &week, now, &utc);
        assert_eq!(
            report.untracked,
            vec![UntrackedAgent {
                agent: Agent::Cursor,
                label: "Cursor".into(),
                sessions: 2,
            }]
        );
        assert_eq!(report.session_count, 1);

        let all = usage_in(&sessions, &UsageOptions::default(), now, &utc);
        assert_eq!(all.untracked[0].sessions, 3);

        let codex_only = UsageOptions {
            agent: Some(Agent::Codex),
            ..week
        };
        let got = usage_in(&sessions, &codex_only, now, &utc).untracked;
        assert!(got.is_empty(), "{got:?}");
    }
}
