//! The Usage page's detail: tokens per hour, day, or month bucket, per agent (whatever
//! is hidden), per project and model with their own series, a weekday × hour grid in
//! local time, and the total of the period before, all counted the way a
//! [`Count`] preset asks. Pure, like [`crate::usage`]: it reads the
//! [`UsageSlot`](crate::model::UsageSlot)s the adapters recorded and nothing else.
//!
//! Counting never changes here: a slot's [`TokenTotals`] are summed as recorded; the
//! preset only picks which kinds a "counted" number adds up.

use std::collections::{HashMap, HashSet};

use chrono::{Datelike, Days, NaiveDate, TimeZone, Timelike};
use serde::{Deserialize, Serialize};
use yardmaster_core::Agent;

use crate::model::{RateLimits, Session, TokenTotals};
use crate::usage::{
    day_start_ms, local_date, untracked, usage_agent, usage_label, vendor_order, UntrackedAgent,
    UsageOptions,
};

const HOUR_MS: u64 = 3_600_000;
/// "All" charts days up to this many, months beyond.
const ALL_DAYS_MAX: i64 = 92;

/// Which kinds of token every counted number adds up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Count {
    /// Input, cache reads, cache writes, output.
    #[default]
    All,
    /// Everything but cache reads.
    NoCacheReads,
    /// Input and output.
    Fresh,
    /// Output only (reasoning included, as recorded).
    Output,
}

/// One kind of token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Uncached input.
    Input,
    /// Input served from the prompt cache.
    CacheRead,
    /// Input written to the prompt cache.
    CacheWrite,
    /// Output.
    Output,
}

impl Count {
    /// The kinds this preset counts, in table order.
    #[must_use]
    pub fn kinds(self) -> &'static [Kind] {
        match self {
            Self::All => &[Kind::Input, Kind::CacheRead, Kind::CacheWrite, Kind::Output],
            Self::NoCacheReads => &[Kind::Input, Kind::CacheWrite, Kind::Output],
            Self::Fresh => &[Kind::Input, Kind::Output],
            Self::Output => &[Kind::Output],
        }
    }

    /// Whether `kind` is counted.
    #[must_use]
    pub fn counts(self, kind: Kind) -> bool {
        self.kinds().contains(&kind)
    }

    /// The counted kinds of `t`, added up.
    #[must_use]
    pub fn of(self, t: &TokenTotals) -> u64 {
        self.kinds().iter().fold(0u64, |sum, k| {
            sum.saturating_add(match k {
                Kind::Input => t.input,
                Kind::CacheRead => t.cache_read,
                Kind::CacheWrite => t.cache_write,
                Kind::Output => t.output,
            })
        })
    }
}

/// The period a detail covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span {
    /// The last 24 local hours, the current one included, by hour.
    Hours24,
    /// Local calendar days, today included, by day (at least 1).
    Days(u32),
    /// The same days by local hour, from the first day's midnight up to the current
    /// hour (the Prices page's 7 d in hours).
    DayHours(u32),
    /// Today by local hour, midnight to midnight (23 to 25 hours on a clock change),
    /// the hours still to come empty; the period before is yesterday (the Now tab).
    Today,
    /// Everything on disk: by day when it spans at most 92 days, else by month.
    All,
}

/// What a bucket is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    /// One local hour.
    Hour,
    /// One local day.
    Day,
    /// One local calendar month.
    Month,
}

/// What a detail covers and counts.
#[derive(Debug, Clone)]
pub struct DetailOptions {
    /// The period.
    pub span: Span,
    /// The kinds counted.
    pub count: Count,
    /// Agents left out of every number except their own (see [`UsageDetail::agents`]);
    /// Antigravity and Gemini CLI count as one, see [`usage_agent`].
    pub hidden: Vec<Agent>,
}

/// One agent's counted tokens in a bucket, cell, or group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentCount {
    /// The [`usage_agent`].
    pub agent: Agent,
    /// Counted tokens.
    pub counted: u64,
}

/// One hour, day, or month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Bucket {
    /// Local start, milliseconds since the Unix epoch.
    pub start_ms: u64,
    /// The bucket holding now.
    pub current: bool,
    /// Every kind, as recorded, of the agents shown.
    pub tokens: TokenTotals,
    /// Counted tokens of the agents shown.
    pub counted: u64,
    /// Sessions of the agents shown with any use in the bucket.
    pub sessions: usize,
    /// Counted tokens per agent, hidden ones included, in [`vendor_order`].
    pub agents: Vec<AgentCount>,
}

/// One agent over the period, whether hidden or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentDetail {
    /// The [`usage_agent`].
    pub agent: Agent,
    /// "Gemini", "Claude Code".
    pub label: String,
    /// Every kind, as recorded.
    pub tokens: TokenTotals,
    /// Counted tokens.
    pub counted: u64,
    /// Sessions with any use in the period.
    pub sessions: usize,
    /// The model with the most counted tokens; none without use or a recorded model.
    pub model: Option<String>,
    /// Counted tokens per bucket.
    pub series: Vec<u64>,
}

/// One project or model over the period, from the agents shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GroupDetail {
    /// Folder path or model id; empty is "not recorded".
    pub key: String,
    /// Every kind, as recorded.
    pub tokens: TokenTotals,
    /// Counted tokens.
    pub counted: u64,
    /// Sessions that contributed.
    pub sessions: usize,
    /// Counted tokens per agent, in [`vendor_order`].
    pub agents: Vec<AgentCount>,
    /// Counted tokens per bucket.
    pub series: Vec<u64>,
}

/// One weekday-and-hour cell of the grid.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HeatCell {
    /// Counted tokens of the agents shown.
    pub counted: u64,
    /// The same per agent, in [`vendor_order`].
    pub agents: Vec<AgentCount>,
}

/// The Usage page's numbers.
#[derive(Debug, Clone, Serialize)]
pub struct UsageDetail {
    /// What each bucket is.
    pub step: Step,
    /// Oldest first; the last holds now.
    pub buckets: Vec<Bucket>,
    /// Every kind in the period, as recorded, of the agents shown.
    pub tokens: TokenTotals,
    /// Counted tokens of the agents shown.
    pub counted: u64,
    /// Counted tokens of the agents shown in the period of the same length just before;
    /// none for [`Span::All`] or when nothing on disk is older than the period.
    pub previous: Option<u64>,
    /// Sessions of the agents shown with any use in the period.
    pub sessions: usize,
    /// Every agent with tokens on disk, hidden ones included, in [`vendor_order`].
    pub agents: Vec<AgentDetail>,
    /// Per folder, most counted first.
    pub projects: Vec<GroupDetail>,
    /// Per model, most counted first.
    pub models: Vec<GroupDetail>,
    /// Seven rows, Monday first, of 24 local hours each.
    pub heat: Vec<Vec<HeatCell>>,
    /// The newest Codex rate-limit snapshot, whatever its age.
    pub rate_limits: Option<RateLimits>,
    /// Agents used in the period that keep no token counts on disk, hidden ones left out.
    pub untracked: Vec<UntrackedAgent>,
}

/// How bucket starts and indices are found.
pub(crate) enum Layout {
    Hours { first_ms: u64 },
    Days { first: NaiveDate },
    Months { first: i32 },
}

impl Layout {
    pub(crate) fn step(&self) -> Step {
        match self {
            Self::Hours { .. } => Step::Hour,
            Self::Days { .. } => Step::Day,
            Self::Months { .. } => Step::Month,
        }
    }

    pub(crate) fn index<Tz: TimeZone>(&self, tz: &Tz, ms: u64, len: usize) -> Option<usize> {
        let i = match self {
            Self::Hours { first_ms } => {
                usize::try_from(ms.checked_sub(*first_ms)? / HOUR_MS).ok()?
            }
            Self::Days { first } => {
                let d = local_date(tz, ms)?;
                usize::try_from((d - *first).num_days()).ok()?
            }
            Self::Months { first } => {
                usize::try_from(month_index(local_date(tz, ms)?) - first).ok()?
            }
        };
        (i < len).then_some(i)
    }

    pub(crate) fn start_ms<Tz: TimeZone>(&self, tz: &Tz, i: usize) -> u64 {
        match self {
            Self::Hours { first_ms } => first_ms + i as u64 * HOUR_MS,
            Self::Days { first } => first
                .checked_add_days(Days::new(i as u64))
                .and_then(|d| day_start_ms(tz, &d.to_string()))
                .unwrap_or_default(),
            Self::Months { first } => {
                let m = first + i32::try_from(i).unwrap_or(i32::MAX);
                NaiveDate::from_ymd_opt(m.div_euclid(12), m.rem_euclid(12).unsigned_abs() + 1, 1)
                    .and_then(|d| day_start_ms(tz, &d.to_string()))
                    .unwrap_or_default()
            }
        }
    }
}

fn month_index(d: NaiveDate) -> i32 {
    d.year() * 12 + i32::try_from(d.month0()).unwrap_or(0)
}

/// Milliseconds from UTC to local time at `ms` (negative west of Greenwich).
fn offset_ms<Tz: TimeZone>(tz: &Tz, ms: u64) -> i64 {
    i64::try_from(ms)
        .ok()
        .and_then(|ms| tz.timestamp_millis_opt(ms).single())
        .map_or(0, |t| {
            t.naive_local().and_utc().timestamp_millis()
                - t.naive_utc().and_utc().timestamp_millis()
        })
}

/// Start of the local hour holding `now_ms`.
fn hour_start<Tz: TimeZone>(tz: &Tz, now_ms: u64) -> u64 {
    let into = i64::try_from(now_ms)
        .unwrap_or(i64::MAX)
        .saturating_add(offset_ms(tz, now_ms))
        .rem_euclid(3_600_000)
        .unsigned_abs();
    now_ms.saturating_sub(into)
}

/// The first of `n` local days ending `today`, and where the `n` days before it start
/// and end.
fn days_back<Tz: TimeZone>(tz: &Tz, today: NaiveDate, n: u32) -> (NaiveDate, Option<(u64, u64)>) {
    let n = n.max(1);
    let first = today
        .checked_sub_days(Days::new(u64::from(n - 1)))
        .unwrap_or(today);
    let before = first.checked_sub_days(Days::new(u64::from(n)));
    let start = day_start_ms(tz, &first.to_string()).unwrap_or_default();
    let previous = before
        .and_then(|b| day_start_ms(tz, &b.to_string()))
        .map(|b| (b, start));
    (first, previous)
}

/// The buckets for `span`, as a layout, a count, and where the period before starts
/// and ends (none for [`Span::All`]). `earliest` is the oldest slot on disk.
pub(crate) fn layout<Tz: TimeZone>(
    span: Span,
    now_ms: u64,
    earliest: Option<u64>,
    tz: &Tz,
) -> (Layout, usize, Option<(u64, u64)>) {
    let today = local_date(tz, now_ms).unwrap_or_default();
    match span {
        Span::Hours24 => {
            let current = hour_start(tz, now_ms);
            let first_ms = current.saturating_sub(23 * HOUR_MS);
            let previous = (first_ms.saturating_sub(24 * HOUR_MS), first_ms);
            (Layout::Hours { first_ms }, 24, Some(previous))
        }
        Span::Days(n) => {
            let (first, previous) = days_back(tz, today, n);
            (Layout::Days { first }, n.max(1) as usize, previous)
        }
        Span::DayHours(n) => {
            let (first, previous) = days_back(tz, today, n);
            let first_ms = day_start_ms(tz, &first.to_string()).unwrap_or_default();
            let hours = hour_start(tz, now_ms).saturating_sub(first_ms) / HOUR_MS;
            let len = usize::try_from(hours).unwrap_or(0).saturating_add(1);
            (Layout::Hours { first_ms }, len, previous)
        }
        Span::Today => {
            let (_, previous) = days_back(tz, today, 1);
            let first_ms = day_start_ms(tz, &today.to_string()).unwrap_or_default();
            let hours = today
                .succ_opt()
                .and_then(|next| day_start_ms(tz, &next.to_string()))
                .map_or(24, |end| end.saturating_sub(first_ms).div_ceil(HOUR_MS));
            let len = usize::try_from(hours).unwrap_or(24).max(1);
            (Layout::Hours { first_ms }, len, previous)
        }
        Span::All => {
            let first = earliest.and_then(|ms| local_date(tz, ms)).unwrap_or(today);
            let first = first.min(today);
            let days = (today - first).num_days();
            if days < ALL_DAYS_MAX {
                let len = usize::try_from(days + 1).unwrap_or(1);
                (Layout::Days { first }, len, None)
            } else {
                let (a, b) = (month_index(first), month_index(today));
                let len = usize::try_from(b - a + 1).unwrap_or(1);
                (Layout::Months { first: a }, len, None)
            }
        }
    }
}

#[derive(Default)]
struct Group {
    tokens: TokenTotals,
    counted: u64,
    sessions: HashSet<usize>,
    agents: HashMap<Agent, u64>,
    series: Vec<u64>,
}

/// One slot's use, as every group adds it.
struct Hit<'a> {
    agent: &'a Agent,
    tokens: &'a TokenTotals,
    counted: u64,
    session: usize,
    bucket: usize,
}

impl Group {
    /// Tokens, the counted sum, and the session; no agent split or series.
    fn count(&mut self, hit: &Hit<'_>) {
        self.tokens.add(hit.tokens);
        self.counted = self.counted.saturating_add(hit.counted);
        if hit.tokens.total() > 0 {
            self.sessions.insert(hit.session);
        }
    }

    /// [`Self::count`], the agent split, and the series over `n` buckets.
    fn add(&mut self, hit: &Hit<'_>, n: usize) {
        self.count(hit);
        *self.agents.entry(hit.agent.clone()).or_default() += hit.counted;
        if self.series.len() < n {
            self.series.resize(n, 0);
        }
        if let Some(v) = self.series.get_mut(hit.bucket) {
            *v = v.saturating_add(hit.counted);
        }
    }
}

fn agent_counts(map: HashMap<Agent, u64>) -> Vec<AgentCount> {
    let mut out: Vec<AgentCount> = map
        .into_iter()
        .filter(|(_, c)| *c > 0)
        .map(|(agent, counted)| AgentCount { agent, counted })
        .collect();
    out.sort_by(|a, b| vendor_order(&a.agent, &b.agent));
    out
}

fn ranked(groups: HashMap<String, Group>, n: usize) -> Vec<GroupDetail> {
    let mut out: Vec<GroupDetail> = groups
        .into_iter()
        .filter(|(_, g)| g.counted > 0)
        .map(|(key, mut g)| {
            g.series.resize(n, 0);
            GroupDetail {
                key,
                tokens: g.tokens,
                counted: g.counted,
                sessions: g.sessions.len(),
                agents: agent_counts(g.agents),
                series: g.series,
            }
        })
        .collect();
    out.sort_by(|a, b| b.counted.cmp(&a.counted).then_with(|| a.key.cmp(&b.key)));
    out
}

/// [`detail_in`] in the user's time zone, up to now.
#[must_use]
pub fn detail(sessions: &[Session], options: &DetailOptions) -> UsageDetail {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    detail_in(sessions, options, now_ms, &chrono::Local)
}

/// [`detail_in`] in UTC, so callers without a time-zone crate of their own can test
/// their views on fixed numbers.
#[must_use]
pub fn detail_utc(sessions: &[Session], options: &DetailOptions, now_ms: u64) -> UsageDetail {
    detail_in(sessions, options, now_ms, &chrono::Utc)
}

/// The Usage page's numbers for `sessions` in `tz` at `now_ms`; pure, for tests.
#[must_use]
#[allow(clippy::too_many_lines)] // one pass over the slots fills every view at once
pub fn detail_in<Tz: TimeZone>(
    sessions: &[Session],
    options: &DetailOptions,
    now_ms: u64,
    tz: &Tz,
) -> UsageDetail {
    let count = options.count;
    let hidden: Vec<Agent> = options.hidden.iter().map(usage_agent).collect();
    let earliest = sessions
        .iter()
        .flat_map(|s| s.usage.iter().map(|u| u.start_ms))
        .min();
    let (layout, n, previous_span) = layout(options.span, now_ms, earliest, tz);
    let step = layout.step();
    let period_start = layout.start_ms(tz, 0);
    let now_index = layout.index(tz, now_ms, n);

    let mut buckets: Vec<Group> = (0..n).map(|_| Group::default()).collect();
    let mut agents: HashMap<Agent, (Group, HashMap<String, u64>)> = HashMap::new();
    let mut projects: HashMap<String, Group> = HashMap::new();
    let mut models: HashMap<String, Group> = HashMap::new();
    let mut heat: Vec<Vec<Group>> = (0..7)
        .map(|_| (0..24).map(|_| Group::default()).collect())
        .collect();
    let mut all = Group::default();
    let mut previous = 0u64;
    let mut older = false;
    let mut rate_limits: Option<&RateLimits> = None;

    for (index, s) in sessions.iter().enumerate() {
        if let Some(r) = &s.rate_limits {
            if rate_limits.is_none_or(|best| r.at_ms > best.at_ms) {
                rate_limits = Some(r);
            }
        }
        let group = usage_agent(&s.agent);
        let shown = !hidden.contains(&group);
        if !s.usage.is_empty() {
            agents.entry(group.clone()).or_default();
        }
        let folder = s
            .cwd
            .as_deref()
            .map(|c| c.display().to_string())
            .unwrap_or_default();
        for slot in &s.usage {
            let c = count.of(&slot.tokens);
            let Some(i) = layout.index(tz, slot.start_ms, n) else {
                if shown && slot.start_ms < period_start {
                    older = true;
                    if previous_span.is_some_and(|(a, b)| (a..b).contains(&slot.start_ms)) {
                        previous = previous.saturating_add(c);
                    }
                }
                continue;
            };
            let hit = Hit {
                agent: &group,
                tokens: &slot.tokens,
                counted: c,
                session: index,
                bucket: i,
            };
            let model = slot.model.clone().unwrap_or_default();
            let (own, own_models) = agents.entry(group.clone()).or_default();
            own.add(&hit, n);
            *own_models.entry(model.clone()).or_default() += c;
            let Some(bucket) = buckets.get_mut(i) else {
                continue;
            };
            *bucket.agents.entry(group.clone()).or_default() += c;
            if !shown {
                continue;
            }
            bucket.count(&hit);
            all.count(&hit);
            projects.entry(folder.clone()).or_default().add(&hit, n);
            models.entry(model).or_default().add(&hit, n);
            let cell = i64::try_from(slot.start_ms)
                .ok()
                .and_then(|ms| tz.timestamp_millis_opt(ms).single())
                .and_then(|t| {
                    let day = t.weekday().num_days_from_monday() as usize;
                    heat.get_mut(day)?.get_mut(t.hour() as usize)
                });
            if let Some(cell) = cell {
                cell.add(&hit, 0);
            }
        }
    }

    let mut agent_list: Vec<AgentDetail> = agents
        .into_iter()
        .map(|(agent, (mut g, models))| {
            g.series.resize(n, 0);
            let model = models
                .into_iter()
                .filter(|(m, c)| *c > 0 && !m.is_empty())
                .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
                .map(|(m, _)| m);
            AgentDetail {
                label: usage_label(&agent),
                agent,
                tokens: g.tokens,
                counted: g.counted,
                sessions: g.sessions.len(),
                model,
                series: g.series,
            }
        })
        .collect();
    agent_list.sort_by(|a, b| vendor_order(&a.agent, &b.agent));

    let first_day = match options.span {
        Span::All => None,
        _ => local_date(tz, period_start),
    };
    let today = local_date(tz, now_ms).unwrap_or_default();
    let mut quiet = untracked(sessions, &UsageOptions::default(), first_day, today, tz);
    quiet.retain(|u| !hidden.contains(&usage_agent(&u.agent)));

    UsageDetail {
        step,
        buckets: buckets
            .into_iter()
            .enumerate()
            .map(|(i, b)| Bucket {
                start_ms: layout.start_ms(tz, i),
                current: now_index == Some(i),
                tokens: b.tokens,
                counted: b.counted,
                sessions: b.sessions.len(),
                agents: agent_counts(b.agents),
            })
            .collect(),
        tokens: all.tokens,
        counted: all.counted,
        previous: (previous_span.is_some() && older).then_some(previous),
        sessions: all.sessions.len(),
        agents: agent_list,
        projects: ranked(projects, n),
        models: ranked(models, n),
        heat: heat
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|cell| HeatCell {
                        counted: cell.counted,
                        agents: agent_counts(cell.agents),
                    })
                    .collect()
            })
            .collect(),
        rate_limits: rate_limits.cloned(),
        untracked: quiet,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use chrono::FixedOffset;

    use super::*;
    use crate::model::SlotSink;

    /// 2026-10-03T00:00:00Z, a Saturday.
    const OCT_3: u64 = 1_790_985_600_000;
    const DAY: u64 = 24 * HOUR_MS;

    fn t(input: u64, cache_read: u64, output: u64) -> TokenTotals {
        TokenTotals {
            input,
            cache_read,
            cache_write: 0,
            output,
            reasoning: 0,
        }
    }

    fn session(agent: Agent, id: &str, cwd: &str, uses: &[(u64, &str, TokenTotals)]) -> Session {
        let mut s = Session::new(agent, id.into(), PathBuf::from(id));
        s.cwd = Some(PathBuf::from(cwd));
        let mut sink = SlotSink::default();
        for (at, model, tokens) in uses {
            sink.add(*at, Some(model), tokens);
        }
        s.usage = sink.into_slots();
        s
    }

    fn options(span: Span, count: Count, hidden: &[Agent]) -> DetailOptions {
        DetailOptions {
            span,
            count,
            hidden: hidden.to_vec(),
        }
    }

    fn utc() -> FixedOffset {
        FixedOffset::east_opt(0).unwrap()
    }

    #[test]
    fn presets_pick_kinds() {
        let x = TokenTotals {
            input: 1,
            cache_read: 10,
            cache_write: 100,
            output: 1000,
            reasoning: 7,
        };
        assert_eq!(Count::All.of(&x), 1111);
        assert_eq!(Count::NoCacheReads.of(&x), 1101);
        assert_eq!(Count::Fresh.of(&x), 1001);
        assert_eq!(Count::Output.of(&x), 1000);
        assert!(!Count::Fresh.counts(Kind::CacheWrite));
        assert_eq!(
            serde_json::to_string(&Count::NoCacheReads).unwrap(),
            "\"no-cache-reads\""
        );
    }

    #[test]
    fn hours_end_with_the_current_local_hour() {
        // 15:40 UTC, 18:40 in UTC+3; a :30 zone still gets whole local hours.
        let now = OCT_3 + 15 * HOUR_MS + 40 * 60_000;
        let s = [session(
            Agent::ClaudeCode,
            "a",
            "/w/app",
            &[
                (now - 10 * 60_000, "opus", t(5, 0, 1)),
                (now - 23 * HOUR_MS, "opus", t(7, 0, 0)),
                (now - 25 * HOUR_MS, "opus", t(100, 0, 0)),
                (now - 50 * HOUR_MS, "opus", t(1000, 0, 0)),
            ],
        )];
        let plus3 = FixedOffset::east_opt(3 * 3600).unwrap();
        let d = detail_in(&s, &options(Span::Hours24, Count::All, &[]), now, &plus3);
        assert_eq!(d.step, Step::Hour);
        assert_eq!(d.buckets.len(), 24);
        assert_eq!(d.buckets[23].start_ms, OCT_3 + 15 * HOUR_MS);
        assert!(d.buckets[23].current);
        assert_eq!(d.buckets[23].counted, 6);
        assert_eq!(d.buckets[0].counted, 7);
        assert_eq!(d.counted, 13);
        assert_eq!(d.previous, Some(100), "the 24 hours before, not older");

        let half = FixedOffset::east_opt(5 * 3600 + 1800).unwrap();
        let d = detail_in(&s, &options(Span::Hours24, Count::All, &[]), now, &half);
        // 21:10 local: the current hour started at 21:00 local, 15:30 UTC.
        assert_eq!(d.buckets[23].start_ms, OCT_3 + 15 * HOUR_MS + 30 * 60_000);
    }

    #[test]
    fn days_previous_period_and_presets() {
        let now = OCT_3 + 12 * HOUR_MS;
        let s = [
            session(
                Agent::ClaudeCode,
                "a",
                "/w/app",
                &[
                    (OCT_3, "opus", t(10, 50, 5)),
                    (OCT_3 - 8 * DAY, "opus", t(3, 0, 0)),
                ],
            ),
            session(
                Agent::Codex,
                "c",
                "/w/api",
                &[(OCT_3 - DAY, "gpt", t(20, 0, 2))],
            ),
        ];
        let week = detail_in(&s, &options(Span::Days(7), Count::All, &[]), now, &utc());
        assert_eq!(week.step, Step::Day);
        assert_eq!(week.buckets.len(), 7);
        assert_eq!(week.counted, 87);
        assert_eq!(week.previous, Some(3));
        assert_eq!(week.sessions, 2);
        assert_eq!(week.tokens.cache_read, 50);

        let fresh = detail_in(&s, &options(Span::Days(7), Count::Fresh, &[]), now, &utc());
        assert_eq!(fresh.counted, 37);
        assert_eq!(fresh.tokens.cache_read, 50, "raw kinds stay as recorded");
        assert_eq!(fresh.projects[0].key, "/w/api", "ranked by counted tokens");

        let day = options(Span::Days(1), Count::All, &[]);
        let today = detail_in(&s[1..], &day, now, &utc());
        assert_eq!(today.previous, Some(22), "yesterday");
        // Use older than the period before still says there is an earlier period.
        let claude = detail_in(&s[..1], &day, now, &utc());
        assert_eq!(claude.previous, Some(0));
        // Nothing older than the period: no earlier period.
        let week = options(Span::Days(7), Count::All, &[]);
        let codex_week = detail_in(&s[1..], &week, now, &utc());
        assert_eq!(codex_week.previous, None);
    }

    #[test]
    fn hidden_agents_keep_their_own_card_only() {
        let now = OCT_3 + 12 * HOUR_MS;
        let s = [
            session(
                Agent::ClaudeCode,
                "a",
                "/w/app",
                &[
                    (OCT_3, "opus", t(10, 0, 0)),
                    (OCT_3 + HOUR_MS, "haiku", t(1, 0, 0)),
                ],
            ),
            session(
                Agent::Antigravity,
                "g",
                "/w/app",
                &[(OCT_3, "gemini", t(4, 0, 0))],
            ),
            session(Agent::Codex, "c", "/w/api", &[(OCT_3, "gpt", t(20, 0, 0))]),
            session(
                Agent::OpenCode,
                "o",
                "/w/x",
                &[(OCT_3 - 400 * DAY, "glm", t(1, 0, 0))],
            ),
        ];
        let d = detail_in(
            &s,
            &options(Span::Days(7), Count::All, &[Agent::Codex, Agent::GeminiCli]),
            now,
            &utc(),
        );
        assert_eq!(d.counted, 11);
        assert_eq!(d.sessions, 1);
        let labels: Vec<&str> = d.agents.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["Claude Code", "Codex", "Gemini", "OpenCode"]);
        let codex = &d.agents[1];
        assert_eq!((codex.counted, codex.sessions), (20, 1));
        assert_eq!(codex.series[6], 20);
        assert_eq!(d.agents[0].model.as_deref(), Some("opus"));
        // An agent with only old use still has a card.
        assert_eq!(d.agents[3].counted, 0);
        let today = &d.buckets[6];
        assert_eq!(today.counted, 11);
        assert_eq!(today.agents.len(), 3, "bucket splits ignore hiding");
        assert_eq!(d.projects.len(), 1);
        assert_eq!(d.models[0].key, "opus");
        assert_eq!(d.models[0].series[6], 10);
    }

    #[test]
    fn day_hours_cover_whole_local_days_by_hour() {
        let now = OCT_3 + 12 * HOUR_MS + 30 * 60_000;
        let s = [session(
            Agent::Codex,
            "c",
            "/w",
            &[
                (OCT_3 - 6 * DAY, "gpt", t(4, 0, 0)),
                (OCT_3 - 7 * DAY, "gpt", t(9, 0, 0)),
            ],
        )];
        let d = detail_in(
            &s,
            &options(Span::DayHours(7), Count::All, &[]),
            now,
            &utc(),
        );
        assert_eq!(d.step, Step::Hour);
        assert_eq!(d.buckets.len(), 6 * 24 + 13);
        assert_eq!(d.buckets[0].counted, 4);
        assert_eq!(
            d.previous,
            Some(9),
            "the seven days before, as with Days(7)"
        );
    }

    #[test]
    fn today_covers_the_whole_local_day_with_yesterday_before() {
        // 15:40 UTC, 18:40 in UTC+3: today in UTC+3 started at 21:00 UTC the day before.
        let now = OCT_3 + 15 * HOUR_MS + 40 * 60_000;
        let midnight = OCT_3 - 3 * HOUR_MS;
        let s = [
            session(
                Agent::ClaudeCode,
                "a",
                "/w/app",
                &[
                    (midnight + 5 * 60_000, "opus", t(3, 0, 0)),
                    (now - 10 * 60_000, "opus", t(5, 0, 1)),
                    (midnight - 2 * HOUR_MS, "opus", t(40, 0, 0)),
                    (midnight - 2 * DAY, "opus", t(900, 0, 0)),
                ],
            ),
            session(
                Agent::Antigravity,
                "g",
                "/w/app",
                &[(now - 30 * 60_000, "gemini", t(10, 0, 0))],
            ),
        ];
        let plus3 = FixedOffset::east_opt(3 * 3600).unwrap();
        let d = detail_in(&s, &options(Span::Today, Count::All, &[]), now, &plus3);
        assert_eq!(d.step, Step::Hour);
        assert_eq!(
            d.buckets.len(),
            24,
            "midnight to midnight, later hours included"
        );
        assert_eq!(d.buckets[0].start_ms, midnight);
        assert_eq!(d.buckets[0].counted, 3);
        assert!(d.buckets[18].current, "18:40 local");
        assert_eq!(d.buckets.iter().filter(|b| b.current).count(), 1);
        assert_eq!(d.buckets[18].counted, 16);
        assert_eq!(d.buckets[23].counted, 0, "still to come");
        assert_eq!(d.counted, 19);
        assert_eq!(d.previous, Some(40), "yesterday only");
        let gemini = d
            .agents
            .iter()
            .find(|a| a.agent == Agent::GeminiCli)
            .unwrap();
        assert_eq!(gemini.counted, 10, "the Gemini app counts as Gemini");
        assert_eq!(gemini.series.len(), 24);
    }

    #[test]
    fn heat_follows_the_local_weekday_and_hour() {
        let now = OCT_3 + 12 * HOUR_MS;
        let s = [session(
            Agent::ClaudeCode,
            "a",
            "/w/app",
            // Friday 22:30 UTC is Saturday 01:30 in UTC+3.
            &[(OCT_3 - HOUR_MS - 30 * 60_000, "opus", t(9, 0, 0))],
        )];
        let plus3 = FixedOffset::east_opt(3 * 3600).unwrap();
        let d = detail_in(&s, &options(Span::Days(7), Count::All, &[]), now, &plus3);
        assert_eq!(d.heat.len(), 7);
        assert_eq!(d.heat[5][1].counted, 9, "Saturday is row 5");
        assert_eq!(d.heat[5][1].agents[0].agent, Agent::ClaudeCode);
        let d = detail_in(&s, &options(Span::Days(7), Count::All, &[]), now, &utc());
        assert_eq!(d.heat[4][22].counted, 9, "Friday 22:00 in UTC");
    }

    #[test]
    fn all_goes_from_days_to_months() {
        let now = OCT_3 + 12 * HOUR_MS;
        let short = [session(
            Agent::Codex,
            "c",
            "/w",
            &[(OCT_3 - 10 * DAY, "gpt", t(1, 0, 0))],
        )];
        let d = detail_in(&short, &options(Span::All, Count::All, &[]), now, &utc());
        assert_eq!((d.step, d.buckets.len(), d.previous), (Step::Day, 11, None));

        let long = [session(
            Agent::Codex,
            "c",
            "/w",
            &[
                (OCT_3 - 200 * DAY, "gpt", t(1, 0, 0)),
                (OCT_3, "gpt", t(2, 0, 0)),
            ],
        )];
        let d = detail_in(&long, &options(Span::All, Count::All, &[]), now, &utc());
        assert_eq!(d.step, Step::Month);
        // 2026-03-17 → 2026-10: eight months.
        assert_eq!(d.buckets.len(), 8);
        assert_eq!(d.buckets[7].counted, 2);
        assert_eq!(d.buckets[0].counted, 1);
        assert_eq!(d.buckets[7].start_ms, OCT_3 - 2 * DAY, "1 October");
    }
}
