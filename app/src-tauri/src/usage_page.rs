//! The main window's Usage page: raw numbers for its KPI row, agent cards, weekday ×
//! hour grid, top projects, running totals, and breakdown table, built from
//! `yardmaster_agents::usage_detail` for one range and Count preset. Every fact (sums,
//! shares, deltas, the cumulative curves, heat steps, the busiest hour) is computed
//! here; the page only formats numbers and dates in the user's language. Plan limits
//! come from `usage_view` like the rest of the app, each card picking the window
//! [`crate::usage_view::Limits::closest`] names first.

use std::path::Path;

use serde::{Deserialize, Serialize};
use yardmaster_agents::usage::usage_label;
use yardmaster_agents::usage_detail::{
    AgentCount, Count, DetailOptions, GroupDetail, Kind, Span, Step, UsageDetail,
};
use yardmaster_agents::{vendor_order, AgentLimits, Session, TokenTotals};
use yardmaster_core::Agent;

use crate::sessions::{project_label, tilde};
use crate::usage_view::{all_limits, untracked_line, Display, Limits};

/// Projects and models sent for the table; the page's own list shows fewer.
const ROWS: usize = 50;

/// The page's period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Range {
    /// The last 24 hours, by hour.
    #[serde(rename = "24h")]
    Hours24,
    /// Seven days, today included.
    #[serde(rename = "7d")]
    Days7,
    /// Thirty days.
    #[serde(rename = "30d")]
    Days30,
    /// Ninety days.
    #[serde(rename = "90d")]
    Days90,
    /// Everything on disk.
    #[serde(rename = "all")]
    All,
}

impl Range {
    fn span(self) -> Span {
        match self {
            Self::Hours24 => Span::Hours24,
            Self::Days7 => Span::Days(7),
            Self::Days30 => Span::Days(30),
            Self::Days90 => Span::Days(90),
            Self::All => Span::All,
        }
    }

    /// The days the price view covers for this range (it counts whole days; 24 h is
    /// today, 0 is everything).
    #[must_use]
    pub fn price_days(self) -> u32 {
        match self {
            Self::Hours24 => 1,
            Self::Days7 => 7,
            Self::Days30 => 30,
            Self::Days90 => 90,
            Self::All => 0,
        }
    }
}

/// What the page asks for.
#[derive(Debug, Clone, Deserialize)]
pub struct UsagePageRequest {
    /// The period.
    pub range: Range,
    /// Which kinds every number counts.
    #[serde(default)]
    pub count: Count,
    /// Agents switched off with their chips (serde names); their cards stay.
    #[serde(default)]
    pub hidden: Vec<Agent>,
}

/// Everything the page draws.
#[derive(Debug, Clone, Serialize)]
pub struct UsagePage {
    /// What a bucket is: `hour`, `day`, or `month`.
    pub step: Step,
    /// The kinds the preset counts; the table shows "—" for the others.
    pub kinds: Vec<Kind>,
    /// The KPI row.
    pub kpis: Kpis,
    /// Oldest first; the last holds now.
    pub buckets: Vec<PageBucket>,
    /// One card per agent with tokens on disk or a limit reading, in vendor order.
    pub agents: Vec<AgentCard>,
    /// Cumulative counted tokens per shown agent with use, one value per bucket.
    pub running: Vec<Running>,
    /// Seven rows, Monday first.
    pub heat: Vec<HeatRow>,
    /// Per folder, most counted first, at most 50.
    pub projects: Vec<PageGroup>,
    /// Per model, most counted first, at most 50.
    pub models: Vec<PageGroup>,
    /// Plan limits per tool, as the Usage view lists them.
    pub limits: Vec<Limits>,
    /// `Not counted: 12 Cursor sessions (…)`.
    pub untracked: Vec<String>,
    /// The days the Prices sheet should cover for this range.
    pub price_days: u32,
}

/// The KPI row, raw numbers only.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Kpis {
    /// Counted tokens of the shown agents.
    pub counted: u64,
    /// The same in the period of the same length before; none when nothing on disk is
    /// that old, or for "All".
    pub previous: Option<u64>,
    /// `counted / previous - 1`; none without a previous period or when it was 0.
    pub change: Option<f64>,
    /// Sessions with any use.
    pub sessions: usize,
    /// Counted tokens per session; none without sessions.
    pub per_session: Option<u64>,
    /// Cache reads ÷ (input + cache reads + cache writes), all kinds whatever the
    /// preset; none without input.
    pub cache_hit: Option<f64>,
    /// Output tokens (reasoning included).
    pub output: u64,
    /// Output ÷ every kind; none without use.
    pub output_share: Option<f64>,
    /// Of the output, reasoning.
    pub reasoning: u64,
    /// The weekday-and-hour cell with the most counted tokens.
    pub busiest: Option<Busiest>,
}

/// The busiest weekday-and-hour cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Busiest {
    /// 0 is Monday.
    pub weekday: u8,
    /// Local hour, 0–23.
    pub hour: u8,
    /// Counted tokens in that cell.
    pub counted: u64,
}

/// One hour, day, or month.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PageBucket {
    /// Local start, milliseconds since the Unix epoch.
    pub start_ms: u64,
    /// The bucket holding now.
    pub current: bool,
    /// Counted tokens of the shown agents.
    pub counted: u64,
    /// Sessions of the shown agents with use.
    pub sessions: usize,
    /// Every kind, as recorded.
    pub tokens: TokenTotals,
    /// Counted tokens per shown agent, in vendor order.
    pub agents: Vec<AgentCount>,
    /// See [`PageGroup::cache_hit`].
    pub cache_hit: Option<f64>,
}

/// One agent's card.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentCard {
    /// The agent (Gemini CLI stands for Gemini CLI and the Gemini app).
    pub agent: Agent,
    /// `Claude Code`, `Gemini`.
    pub label: String,
    /// Counted tokens in the period.
    pub counted: u64,
    /// Sessions with use in the period.
    pub sessions: usize,
    /// Share of every agent's counted tokens, hidden ones included; none when no agent
    /// used any.
    pub share: Option<f64>,
    /// The model with the most counted tokens.
    pub model: Option<String>,
    /// Counted tokens per bucket, whether the agent is hidden or not.
    pub series: Vec<u64>,
    /// Switched off with its chip.
    pub hidden: bool,
}

/// One running-total curve.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Running {
    /// Whose.
    pub agent: Agent,
    /// Its label.
    pub label: String,
    /// Counted tokens up to and including each bucket.
    pub values: Vec<u64>,
}

/// One weekday of the grid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HeatRow {
    /// 0 is Monday.
    pub weekday: u8,
    /// 24 local hours.
    pub cells: Vec<HeatSpot>,
}

/// One weekday-and-hour cell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HeatSpot {
    /// Local hour, 0–23.
    pub hour: u8,
    /// Counted tokens of the shown agents.
    pub counted: u64,
    /// Colour step 0–4 on a square-root scale against the busiest cell, so a few huge
    /// cells do not wash the rest out; -1 for none.
    pub step: i8,
    /// Counted tokens per shown agent, in vendor order.
    pub agents: Vec<AgentCount>,
}

/// One project or model.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PageGroup {
    /// Stable key: the folder path or model id (empty when not recorded).
    pub key: String,
    /// `yardmaster`, `claude-opus-5`, `No folder recorded`.
    pub label: String,
    /// The folder with `~`, for a tooltip.
    pub detail: Option<String>,
    /// Counted tokens.
    pub counted: u64,
    /// Sessions that contributed.
    pub sessions: usize,
    /// Every kind, as recorded.
    pub tokens: TokenTotals,
    /// Cache reads ÷ (input + cache reads + cache writes); none when the preset leaves
    /// cache reads out or there were none.
    pub cache_hit: Option<f64>,
    /// The agent with the most counted tokens here, for the sparkline's colour.
    pub lead: Option<Agent>,
    /// Counted tokens per agent, in vendor order.
    pub agents: Vec<AgentCount>,
    /// Counted tokens per bucket.
    pub series: Vec<u64>,
}

/// The options for `usage_detail::detail`.
#[must_use]
pub fn options(request: &UsagePageRequest) -> DetailOptions {
    DetailOptions {
        span: request.range.span(),
        count: request.count,
        hidden: request.hidden.clone(),
    }
}

/// `part / whole`; none when `whole` is 0.
#[allow(clippy::cast_precision_loss)] // token counts stay far below 2^52
fn ratio(part: u64, whole: u64) -> Option<f64> {
    (whole > 0).then(|| part as f64 / whole as f64)
}

/// Cache reads against all input.
fn hit_rate(t: &TokenTotals) -> Option<f64> {
    let input = t
        .input
        .saturating_add(t.cache_read)
        .saturating_add(t.cache_write);
    ratio(t.cache_read, input)
}

/// [`hit_rate`] for a row: none when the preset leaves cache reads out or none came.
fn row_hit(t: &TokenTotals, count: Count) -> Option<f64> {
    (count.counts(Kind::CacheRead) && t.cache_read > 0)
        .then(|| hit_rate(t))
        .flatten()
}

/// Colour step of `v` against `max`: `floor(sqrt(v / max) * 5)`, at most 4; -1 for 0.
fn heat_step(v: u64, max: u64) -> i8 {
    match ratio(v, max) {
        Some(r) if v > 0 => {
            // In 0..=5 for a ratio in 0..=1.
            #[allow(clippy::cast_possible_truncation)]
            let step = (r.sqrt() * 5.0).floor() as i8;
            step.clamp(0, 4)
        }
        _ => -1,
    }
}

fn shown(agents: &[AgentCount], hidden: &[Agent]) -> Vec<AgentCount> {
    agents
        .iter()
        .filter(|a| !hidden.contains(&a.agent))
        .cloned()
        .collect()
}

fn group(g: &GroupDetail, count: Count, label: String, detail: Option<String>) -> PageGroup {
    PageGroup {
        key: g.key.clone(),
        label,
        detail,
        counted: g.counted,
        sessions: g.sessions,
        tokens: g.tokens,
        cache_hit: row_hit(&g.tokens, count),
        lead: g
            .agents
            .iter()
            .max_by(|a, b| {
                a.counted
                    .cmp(&b.counted)
                    .then_with(|| vendor_order(&b.agent, &a.agent))
            })
            .map(|a| a.agent.clone()),
        agents: g.agents.clone(),
        series: g.series.clone(),
    }
}

fn heat_rows(detail: &UsageDetail, hidden: &[Agent]) -> Vec<HeatRow> {
    let max = detail
        .heat
        .iter()
        .flatten()
        .map(|c| c.counted)
        .max()
        .unwrap_or(0);
    (0u8..)
        .zip(&detail.heat)
        .map(|(weekday, row)| HeatRow {
            weekday,
            cells: (0u8..)
                .zip(row)
                .map(|(hour, c)| HeatSpot {
                    hour,
                    counted: c.counted,
                    step: heat_step(c.counted, max),
                    agents: shown(&c.agents, hidden),
                })
                .collect(),
        })
        .collect()
}

/// The cell with the most counted tokens; of equal cells the first (Monday morning
/// before Sunday night).
fn busiest(heat: &[HeatRow]) -> Option<Busiest> {
    heat.iter()
        .flat_map(|row| row.cells.iter().map(move |c| (row.weekday, c)))
        .filter(|(_, c)| c.counted > 0)
        .fold(None, |best: Option<Busiest>, (weekday, c)| match best {
            Some(b) if b.counted >= c.counted => Some(b),
            _ => Some(Busiest {
                weekday,
                hour: c.hour,
                counted: c.counted,
            }),
        })
}

/// One card per agent with use, plus every tool with a plan-limit reading (a card
/// even before it used a token), in vendor order.
fn cards(detail: &UsageDetail, limits: &[Limits], hidden: &[Agent]) -> Vec<AgentCard> {
    let total: u64 = detail.agents.iter().map(|a| a.counted).sum();
    let mut out: Vec<AgentCard> = detail
        .agents
        .iter()
        .map(|a| AgentCard {
            agent: a.agent.clone(),
            label: a.label.clone(),
            counted: a.counted,
            sessions: a.sessions,
            share: ratio(a.counted, total),
            model: a.model.clone(),
            series: a.series.clone(),
            hidden: hidden.contains(&a.agent),
        })
        .collect();
    for l in limits.iter().filter(|l| !l.windows.is_empty()) {
        if !out.iter().any(|a| a.agent == l.agent) {
            out.push(AgentCard {
                agent: l.agent.clone(),
                label: usage_label(&l.agent),
                counted: 0,
                sessions: 0,
                share: None,
                model: None,
                series: vec![0; detail.buckets.len()],
                hidden: hidden.contains(&l.agent),
            });
        }
    }
    out.sort_by(|a, b| vendor_order(&a.agent, &b.agent));
    out
}

/// Cumulative curves for the shown agents with use.
fn running(cards: &[AgentCard]) -> Vec<Running> {
    cards
        .iter()
        .filter(|a| !a.hidden && a.counted > 0)
        .map(|a| Running {
            agent: a.agent.clone(),
            label: a.label.clone(),
            values: a
                .series
                .iter()
                .scan(0u64, |sum, v| {
                    *sum = sum.saturating_add(*v);
                    Some(*sum)
                })
                .collect(),
        })
        .collect()
}

/// The page for `detail` (computed from `sessions` for `request`). `stored` are the
/// limit readings under `data_dir()/limits`; Codex's comes with the detail.
#[must_use]
pub fn page(
    detail: &UsageDetail,
    sessions: &[Session],
    request: &UsagePageRequest,
    now_ms: u64,
    home: Option<&Path>,
    stored: &[AgentLimits],
    display: Display,
) -> UsagePage {
    let count = request.count;
    let hidden: Vec<Agent> = request
        .hidden
        .iter()
        .map(yardmaster_agents::usage::usage_agent)
        .collect();
    let limits = all_limits(
        sessions,
        None,
        stored,
        detail.rate_limits.as_ref(),
        now_ms,
        display,
    );

    let heat = heat_rows(detail, &hidden);
    let busiest = busiest(&heat);
    let agents = cards(detail, &limits, &hidden);
    let running = running(&agents);

    let all = &detail.tokens;
    let kpis = Kpis {
        counted: detail.counted,
        previous: detail.previous,
        change: detail
            .previous
            .and_then(|p| ratio(detail.counted, p))
            .map(|r| r - 1.0),
        sessions: detail.sessions,
        per_session: u64::try_from(detail.sessions)
            .ok()
            .filter(|n| *n > 0)
            .map(|n| detail.counted / n),
        cache_hit: hit_rate(all),
        output: all.output,
        output_share: ratio(all.output, all.total()),
        reasoning: all.reasoning,
        busiest,
    };

    UsagePage {
        step: detail.step,
        kinds: count.kinds().to_vec(),
        kpis,
        buckets: detail
            .buckets
            .iter()
            .map(|b| PageBucket {
                start_ms: b.start_ms,
                current: b.current,
                counted: b.counted,
                sessions: b.sessions,
                tokens: b.tokens,
                agents: shown(&b.agents, &hidden),
                cache_hit: row_hit(&b.tokens, count),
            })
            .collect(),
        agents,
        running,
        heat,
        projects: detail
            .projects
            .iter()
            .take(ROWS)
            .map(|g| {
                if g.key.is_empty() {
                    group(g, count, project_label(None), None)
                } else {
                    let path = Path::new(&g.key);
                    group(g, count, project_label(Some(path)), Some(tilde(path, home)))
                }
            })
            .collect(),
        models: detail
            .models
            .iter()
            .take(ROWS)
            .map(|g| {
                let label = if g.key.is_empty() {
                    "Model not recorded".to_owned()
                } else {
                    g.key.clone()
                };
                group(g, count, label, None)
            })
            .collect(),
        limits,
        untracked: detail.untracked.iter().map(untracked_line).collect(),
        price_days: request.range.price_days(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use yardmaster_agents::usage_detail::detail_utc;
    use yardmaster_agents::{RateLimits, RateWindow, UsageSlot};

    use super::*;

    const HOUR: u64 = 3_600_000;
    /// 2026-10-03T00:00:00Z, a Saturday.
    const OCT_3: u64 = 1_790_985_600_000;

    fn session(agent: Agent, id: &str, cwd: &str, slots: &[(u64, &str, TokenTotals)]) -> Session {
        let mut s = Session::new(agent, id.into(), PathBuf::from(id));
        s.cwd = Some(PathBuf::from(cwd));
        s.usage = slots
            .iter()
            .map(|(at, model, tokens)| UsageSlot {
                start_ms: *at,
                model: Some((*model).to_owned()),
                tokens: *tokens,
            })
            .collect();
        s
    }

    fn tokens(input: u64, cache_read: u64, output: u64, reasoning: u64) -> TokenTotals {
        TokenTotals {
            input,
            cache_read,
            cache_write: 0,
            output,
            reasoning,
        }
    }

    fn request(range: Range, count: Count, hidden: &[Agent]) -> UsagePageRequest {
        UsagePageRequest {
            range,
            count,
            hidden: hidden.to_vec(),
        }
    }

    fn build(sessions: &[Session], req: &UsagePageRequest, now: u64) -> UsagePage {
        let detail = detail_utc(sessions, &options(req), now);
        page(
            &detail,
            sessions,
            req,
            now,
            Some(Path::new("/home/me")),
            &[],
            Display::default(),
        )
    }

    #[test]
    fn requests_parse() {
        let r: UsagePageRequest =
            serde_json::from_str(r#"{"range":"24h","count":"no-cache-reads","hidden":["codex"]}"#)
                .unwrap();
        assert_eq!(r.range, Range::Hours24);
        assert_eq!(r.count, Count::NoCacheReads);
        assert_eq!(r.hidden, [Agent::Codex]);
        let r: UsagePageRequest = serde_json::from_str(r#"{"range":"all"}"#).unwrap();
        assert_eq!((r.count, r.range.price_days()), (Count::All, 0));
    }

    #[test]
    fn kpis_cards_and_running_totals() {
        let now = OCT_3 + 12 * HOUR;
        let sessions = [
            session(
                Agent::ClaudeCode,
                "a",
                "/home/me/code/app",
                &[
                    (OCT_3 + HOUR, "opus", tokens(100, 300, 100, 40)),
                    (OCT_3 - 24 * HOUR, "opus", tokens(100, 0, 0, 0)),
                    (OCT_3 - 8 * 24 * HOUR, "opus", tokens(50, 0, 0, 0)),
                ],
            ),
            session(
                Agent::Codex,
                "c",
                "/home/me/code/api",
                &[(OCT_3 + 2 * HOUR, "gpt", tokens(400, 0, 100, 0))],
            ),
        ];
        let p = build(&sessions, &request(Range::Days7, Count::All, &[]), now);
        assert_eq!(p.step, Step::Day);
        assert_eq!(p.kpis.counted, 1100);
        assert_eq!(p.kpis.previous, Some(50));
        assert_eq!(p.kpis.change, Some(21.0));
        assert_eq!(p.kpis.sessions, 2);
        assert_eq!(p.kpis.per_session, Some(550));
        assert_eq!(p.kpis.cache_hit, Some(300.0 / 900.0));
        assert_eq!((p.kpis.output, p.kpis.reasoning), (200, 40));
        let busiest = p.kpis.busiest.unwrap();
        // Saturday 01:00 and 02:00 tie at 500: the earlier cell wins.
        assert_eq!(
            (busiest.weekday, busiest.hour, busiest.counted),
            (5, 1, 500)
        );

        let labels: Vec<&str> = p.agents.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["Claude Code", "Codex"]);
        assert_eq!(p.agents[0].share, Some(600.0 / 1100.0));
        assert_eq!(p.running[0].values[5..], [100, 600]);
        assert_eq!(p.projects[0].label, "app");
        assert_eq!(p.projects[0].detail.as_deref(), Some("~/code/app"));
        assert_eq!(p.projects[0].lead, Some(Agent::ClaudeCode));
        assert_eq!(p.projects[1].cache_hit, None, "no cache reads");

        // Output only, Codex hidden: its card stays, every other number leaves it out.
        let p = build(
            &sessions,
            &request(Range::Days7, Count::Output, &[Agent::Codex]),
            now,
        );
        assert_eq!(p.kinds, [Kind::Output]);
        assert_eq!(p.kpis.counted, 100);
        assert!(p.agents[1].hidden);
        assert_eq!(p.agents[1].counted, 100);
        assert_eq!(p.running.len(), 1);
        assert_eq!(p.projects.len(), 1);
        assert_eq!(p.projects[0].cache_hit, None, "cache reads not counted");
        assert!(p.buckets.iter().all(|b| b.agents.len() <= 1));
    }

    #[test]
    fn heat_steps_on_a_square_root_scale() {
        assert_eq!(heat_step(0, 100), -1);
        assert_eq!(heat_step(100, 100), 4);
        assert_eq!(heat_step(1, 100), 0);
        assert_eq!(heat_step(4, 100), 1);
        assert_eq!(heat_step(25, 100), 2);
        assert_eq!(heat_step(5, 0), -1);
    }

    #[test]
    fn a_tool_with_limits_has_a_card_before_any_use() {
        let now = OCT_3;
        let mut codex = session(Agent::Codex, "c", "/w", &[]);
        codex.rate_limits = Some(RateLimits {
            at_ms: now,
            plan: None,
            windows: vec![RateWindow {
                used_percent: 30.0,
                window_minutes: Some(300),
                resets_at_ms: Some(now + HOUR),
                scope: None,
            }],
            source: None,
            resets: None,
        });
        let p = build(&[codex], &request(Range::Hours24, Count::All, &[]), now);
        assert_eq!(p.step, Step::Hour);
        assert_eq!(p.agents.len(), 1);
        assert_eq!(p.agents[0].agent, Agent::Codex);
        assert_eq!(p.agents[0].series.len(), 24);
        assert_eq!(p.kpis.previous, None);
        assert_eq!(p.kpis.busiest, None);
        assert_eq!(p.price_days, 1);
    }
}
