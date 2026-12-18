//! The Now tab's "Usage & limits" numbers: today's tokens by local hour, in total and
//! per agent, yesterday's total beside it, and each agent's share of today. Built from
//! `yardmaster_agents::usage_detail` with [`Span::Today`] and the Usage page's default
//! Count ("all"), so a number here matches the Usage page's for the same day. The view
//! only formats; plan limits come from `usage_view` as everywhere else.

use serde::Serialize;
use yardmaster_agents::usage_detail::{AgentCount, Count, DetailOptions, Span, UsageDetail};
use yardmaster_agents::vendor_order;
use yardmaster_core::Agent;

use crate::usage_view::limits_key;

/// Today's tokens for the Now tab.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct NowUsage {
    /// Tokens counted today (local midnight to now).
    pub today: u64,
    /// Tokens counted yesterday, `None` when nothing was recorded before today.
    pub yesterday: Option<u64>,
    /// One slot per local hour of today (23 to 25 on a clock change), later hours empty.
    pub hours: Vec<NowHour>,
    /// Index of the current hour in `hours`, `None` when the clock is outside today.
    pub current: Option<usize>,
    /// Agents with tokens today, most first.
    pub agents: Vec<NowAgent>,
}

/// One local hour of today.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NowHour {
    /// Start of the hour, epoch ms.
    pub start_ms: u64,
    /// Tokens counted in the hour.
    pub counted: u64,
    /// The same split by agent, most first, agents with none left out.
    pub agents: Vec<AgentCount>,
}

/// One agent's tokens today.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NowAgent {
    /// The agent (the Gemini app counted under Gemini CLI, as in Usage).
    pub agent: Agent,
    /// The id limits rows carry (`limits_key`), to pair the two.
    pub key: String,
    /// Display name ("Gemini" for both Gemini agents).
    pub label: String,
    /// Tokens counted today.
    pub counted: u64,
    /// Share of today's total, 0–1.
    pub share: f64,
    /// Tokens per hour of today, aligned with [`NowUsage::hours`].
    pub series: Vec<u64>,
}

/// The detail options the Now tab reads: today by hour, every kind counted, no agent
/// hidden.
#[must_use]
pub fn options() -> DetailOptions {
    DetailOptions {
        span: Span::Today,
        count: Count::All,
        hidden: Vec::new(),
    }
}

/// The Now tab's numbers from a [`Span::Today`] detail.
#[must_use]
pub fn now_usage(detail: &UsageDetail) -> NowUsage {
    let today = detail.counted;
    let hours = detail
        .buckets
        .iter()
        .map(|b| {
            let mut agents: Vec<AgentCount> =
                b.agents.iter().filter(|a| a.counted > 0).cloned().collect();
            sort_counts(&mut agents);
            NowHour {
                start_ms: b.start_ms,
                counted: b.counted,
                agents,
            }
        })
        .collect();
    let current = detail.buckets.iter().position(|b| b.current);
    let mut agents: Vec<NowAgent> = detail
        .agents
        .iter()
        .filter(|a| a.counted > 0)
        .map(|a| NowAgent {
            agent: a.agent.clone(),
            key: limits_key(&a.agent),
            label: a.label.clone(),
            counted: a.counted,
            share: share(a.counted, today),
            series: a.series.clone(),
        })
        .collect();
    agents.sort_by(|a, b| {
        b.counted
            .cmp(&a.counted)
            .then_with(|| vendor_order(&a.agent, &b.agent))
    });
    NowUsage {
        today,
        yesterday: detail.previous,
        hours,
        current,
        agents,
    }
}

fn sort_counts(counts: &mut [AgentCount]) {
    counts.sort_by(|a, b| {
        b.counted
            .cmp(&a.counted)
            .then_with(|| vendor_order(&a.agent, &b.agent))
    });
}

#[allow(clippy::cast_precision_loss)] // token counts stay far below 2^52
fn share(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use yardmaster_agents::usage_detail::detail_utc;
    use yardmaster_agents::{Session, TokenTotals, UsageSlot};

    use super::*;

    const HOUR: u64 = 3_600_000;
    /// 2026-10-03T00:00:00Z.
    const OCT_3: u64 = 1_790_985_600_000;

    fn session(agent: Agent, id: &str, slots: &[(u64, u64)]) -> Session {
        let mut s = Session::new(agent, id.into(), PathBuf::from(id));
        s.cwd = Some(PathBuf::from("/w/app"));
        s.usage = slots
            .iter()
            .map(|(at, input)| UsageSlot {
                start_ms: *at,
                model: Some("m".to_owned()),
                tokens: TokenTotals {
                    input: *input,
                    cache_read: 1,
                    ..TokenTotals::default()
                },
            })
            .collect();
        s
    }

    #[test]
    fn today_by_hour_with_agents_and_yesterday() {
        let now = OCT_3 + 14 * HOUR + 20 * 60_000;
        let sessions = [
            session(
                Agent::ClaudeCode,
                "c",
                &[(OCT_3 + 9 * HOUR, 99), (OCT_3 + 14 * HOUR, 99)],
            ),
            session(Agent::Codex, "x", &[(OCT_3 + 9 * HOUR + 15 * 60_000, 299)]),
            session(Agent::Antigravity, "g", &[(OCT_3 - 3 * HOUR, 49)]),
        ];
        let u = now_usage(&detail_utc(&sessions, &options(), now));
        // cache reads count under "all": 100 + 100 Claude Code, 300 Codex.
        assert_eq!(u.today, 500);
        assert_eq!(u.yesterday, Some(50));
        assert_eq!(u.hours.len(), 24);
        assert_eq!(u.current, Some(14));
        assert_eq!(u.hours[9].counted, 400);
        assert_eq!(
            u.hours[9].agents,
            vec![
                AgentCount {
                    agent: Agent::Codex,
                    counted: 300
                },
                AgentCount {
                    agent: Agent::ClaudeCode,
                    counted: 100
                },
            ]
        );
        assert!(u.hours[10].agents.is_empty());
        assert_eq!(u.agents.len(), 2, "Gemini used nothing today");
        let (first, second) = (&u.agents[0], &u.agents[1]);
        assert_eq!(first.key, "codex");
        assert!((first.share - 0.6).abs() < 1e-9);
        assert_eq!(second.key, "claude-code");
        assert_eq!(second.counted, 200);
        assert_eq!(second.series[14], 100);
        assert_eq!(second.series.len(), 24);
    }

    #[test]
    fn ties_follow_vendor_order_and_an_empty_day_has_no_share() {
        let now = OCT_3 + 5 * HOUR;
        let sessions = [
            session(Agent::Codex, "x", &[(OCT_3 + HOUR, 9)]),
            session(Agent::ClaudeCode, "c", &[(OCT_3 + 2 * HOUR, 9)]),
        ];
        let u = now_usage(&detail_utc(&sessions, &options(), now));
        assert_eq!(u.agents[0].agent, Agent::ClaudeCode);
        assert_eq!(u.agents[1].agent, Agent::Codex);

        let empty = now_usage(&detail_utc(&[], &options(), now));
        assert_eq!(empty.today, 0);
        assert_eq!(empty.yesterday, None);
        assert!(empty.agents.is_empty());
        assert_eq!(empty.current, Some(5));
        assert!((share(0, 0)).abs() < f64::EPSILON);
    }

    #[test]
    fn the_gemini_app_counts_as_gemini_in_each_hour() {
        let now = OCT_3 + 14 * HOUR;
        let sessions = [
            session(Agent::Antigravity, "app", &[(OCT_3 + 9 * HOUR, 99)]),
            session(Agent::GeminiCli, "cli", &[(OCT_3 + 9 * HOUR, 49)]),
        ];
        let u = now_usage(&detail_utc(&sessions, &options(), now));
        // One Gemini entry per hour, keyed like its limits row: the tooltip's label and
        // colour lookups by that key find the Gemini row.
        assert_eq!(
            u.hours[9].agents,
            vec![AgentCount {
                agent: Agent::GeminiCli,
                counted: 150
            }]
        );
        assert_eq!(u.agents.len(), 1);
        assert_eq!(u.agents[0].key, limits_key(&u.hours[9].agents[0].agent));
    }
}
