//! The Prices page's numbers: the estimated cost per hour or day bucket, per agent,
//! model, and token kind, the cache savings, the tokens no rate covers, and the period
//! of the same length just before. Pure, like [`crate::usage_detail`], whose buckets
//! it shares so token counts agree with the Usage page.
//!
//! Estimates only, at API list price (see [`crate::pricing`] for the fallbacks):
//! computed when asked and never stored. A token without a rate is counted as
//! unpriced, never as zero dollars.

use std::collections::HashMap;

use chrono::TimeZone;
use serde::Serialize;
use yardmaster_core::Agent;

use crate::model::{Session, TokenTotals};
use crate::pricing::{cache_savings, cost_of, unpriced_reason, Cost, Match, PriceBook, Unpriced};
use crate::usage::{local_date, usage_agent, usage_label, vendor_order};
use crate::usage_detail::{layout, Count, Layout, Span, Step};

const HOUR_MS: u64 = 3_600_000;

/// What a price detail covers.
#[derive(Debug, Clone)]
pub struct PriceOptions {
    /// The period ([`Span::DayHours`] for days by hour).
    pub span: Span,
    /// Agents left out of every number except their own row (see
    /// [`PriceDetail::agents`]); Antigravity and Gemini CLI count as one.
    pub hidden: Vec<Agent>,
}

/// One agent's estimate in a bucket.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentAmount {
    /// The [`usage_agent`].
    pub agent: Agent,
    /// Estimated US dollars.
    pub cost: f64,
    /// What its cache reads saved against the uncached input rate.
    pub cache_savings: f64,
}

/// One model's estimate in a bucket.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelAmount {
    /// [`ModelPrices::key`].
    pub key: String,
    /// Estimated US dollars.
    pub cost: f64,
}

/// One hour or day, from the agents shown.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PricedBucket {
    /// Local start, milliseconds since the Unix epoch.
    pub start_ms: u64,
    /// The bucket holding now.
    pub current: bool,
    /// The estimate per token kind.
    pub cost: Cost,
    /// What cache reads saved against the uncached input rate (already in `cost`).
    pub cache_savings: f64,
    /// Tokens with a rate, every kind.
    pub priced_tokens: u64,
    /// Tokens without a rate, every kind.
    pub unpriced_tokens: u64,
    /// Per agent with an estimate, in [`vendor_order`].
    pub agents: Vec<AgentAmount>,
    /// Per priced model, most first.
    pub models: Vec<ModelAmount>,
}

/// The period of the same length just before, from the agents shown.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PreviousPrices {
    /// Its first moment, milliseconds since the Unix epoch.
    pub start_ms: u64,
    /// Where it ends (the period's start), exclusive.
    pub end_ms: u64,
    /// Estimated US dollars.
    pub cost: f64,
    /// Cache savings.
    pub cache_savings: f64,
    /// The estimate per bucket of the same step, oldest first.
    pub buckets: Vec<f64>,
}

/// One agent over the period, hidden or not.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentPrices {
    /// The [`usage_agent`].
    pub agent: Agent,
    /// "Gemini", "Claude Code".
    pub label: String,
    /// Tokens with a rate, every kind.
    pub priced_tokens: u64,
    /// Tokens without a rate, every kind.
    pub unpriced_tokens: u64,
    /// Estimated US dollars.
    pub cost: f64,
    /// Cache savings.
    pub cache_savings: f64,
    /// The estimate per bucket.
    pub series: Vec<f64>,
    /// Cache savings per bucket.
    pub savings_series: Vec<f64>,
    /// Its estimate in the period before; none when the period has no "before" or the
    /// agent kept nothing older than the period.
    pub previous: Option<f64>,
}

/// One model over the period, from the agents shown.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelPrices {
    /// The rate key that priced it, or the recorded name when nothing did (empty when
    /// no model was recorded).
    pub key: String,
    /// The recorded name with the most tokens under this key.
    pub model: String,
    /// Why it has no estimate; none when priced.
    pub unpriced: Option<Unpriced>,
    /// Tokens, every kind.
    pub tokens: u64,
    /// Estimated US dollars (zero when unpriced: read `unpriced`, never show it as $0).
    pub cost: f64,
    /// Cache savings.
    pub cache_savings: f64,
    /// Agents that used it, in [`vendor_order`].
    pub agents: Vec<Agent>,
    /// The agent with the most tokens on it.
    pub lead: Option<Agent>,
}

/// The Prices page's numbers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PriceDetail {
    /// What each bucket is.
    pub step: Step,
    /// Oldest first; the last holds now.
    pub buckets: Vec<PricedBucket>,
    /// The period's estimate per token kind, agents shown.
    pub cost: Cost,
    /// Cache savings, agents shown.
    pub cache_savings: f64,
    /// Tokens with a rate, agents shown.
    pub priced_tokens: u64,
    /// Tokens without a rate, agents shown.
    pub unpriced_tokens: u64,
    /// The period before; none for [`Span::All`] or when nothing shown is older than
    /// the period.
    pub previous: Option<PreviousPrices>,
    /// Every agent with tokens on disk, hidden ones included, in [`vendor_order`].
    pub agents: Vec<AgentPrices>,
    /// Per model in the period, most dollars first, then most tokens.
    pub models: Vec<ModelPrices>,
}

#[derive(Default)]
struct BucketAcc {
    cost: Cost,
    savings: f64,
    priced: u64,
    unpriced: u64,
    agents: HashMap<Agent, (f64, f64)>,
    models: HashMap<String, f64>,
}

struct AgentAcc {
    priced: u64,
    unpriced: u64,
    cost: f64,
    savings: f64,
    series: Vec<f64>,
    savings_series: Vec<f64>,
    previous: f64,
    older: bool,
}

#[derive(Default)]
struct ModelAcc {
    names: HashMap<String, u64>,
    unpriced: Option<Unpriced>,
    tokens: u64,
    cost: f64,
    savings: f64,
    agents: HashMap<Agent, u64>,
}

/// The previous period in buckets of the current layout's step.
fn previous_layout<Tz: TimeZone>(current: &Layout, (a, b): (u64, u64), tz: &Tz) -> (Layout, usize) {
    match current {
        Layout::Hours { .. } => {
            let hours = (b.saturating_sub(a) + HOUR_MS / 2) / HOUR_MS;
            (
                Layout::Hours { first_ms: a },
                usize::try_from(hours).unwrap_or(0),
            )
        }
        Layout::Days { .. } | Layout::Months { .. } => {
            let first = local_date(tz, a).unwrap_or_default();
            let last = local_date(tz, b.saturating_sub(1)).unwrap_or(first);
            let days = (last - first).num_days().saturating_add(1);
            (Layout::Days { first }, usize::try_from(days).unwrap_or(0))
        }
    }
}

/// The most-used name of a count map, ties to the smaller name.
fn most_name(map: &HashMap<String, u64>) -> Option<String> {
    map.iter()
        .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
        .map(|(k, _)| k.clone())
}

/// The agent with the most tokens, ties to the first in [`vendor_order`].
fn lead_agent(map: &HashMap<Agent, u64>) -> Option<Agent> {
    map.iter()
        .max_by(|a, b| a.1.cmp(b.1).then_with(|| vendor_order(b.0, a.0)))
        .map(|(k, _)| k.clone())
}

/// [`price_detail_in`] in the user's time zone, up to now.
#[must_use]
pub fn price_detail(sessions: &[Session], options: &PriceOptions, book: &PriceBook) -> PriceDetail {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    price_detail_in(sessions, options, book, now_ms, &chrono::Local)
}

/// [`price_detail_in`] in UTC, for callers testing their views on fixed numbers.
#[must_use]
pub fn price_detail_utc(
    sessions: &[Session],
    options: &PriceOptions,
    book: &PriceBook,
    now_ms: u64,
) -> PriceDetail {
    price_detail_in(sessions, options, book, now_ms, &chrono::Utc)
}

/// The Prices page's numbers for `sessions` at `book`'s rates, in `tz` at `now_ms`;
/// pure, for tests.
#[must_use]
#[allow(clippy::too_many_lines)] // one pass over the slots fills every view at once
pub fn price_detail_in<Tz: TimeZone>(
    sessions: &[Session],
    options: &PriceOptions,
    book: &PriceBook,
    now_ms: u64,
    tz: &Tz,
) -> PriceDetail {
    let hidden: Vec<Agent> = options.hidden.iter().map(usage_agent).collect();
    let earliest = sessions
        .iter()
        .flat_map(|s| s.usage.iter().map(|u| u.start_ms))
        .min();
    let (layout, n, previous_span) = layout(options.span, now_ms, earliest, tz);
    let period_start = layout.start_ms(tz, 0);
    let now_index = layout.index(tz, now_ms, n);
    let before = previous_span.map(|span| {
        let (l, len) = previous_layout(&layout, span, tz);
        (span, l, len)
    });

    let mut matches: HashMap<String, Option<Match<'_>>> = HashMap::new();
    let mut buckets: Vec<BucketAcc> = (0..n).map(|_| BucketAcc::default()).collect();
    let mut agents: HashMap<Agent, AgentAcc> = HashMap::new();
    let mut models: HashMap<String, ModelAcc> = HashMap::new();
    let mut total = Cost::default();
    let mut savings = 0.0;
    let mut priced_tokens = 0u64;
    let mut unpriced_tokens = 0u64;
    let mut prev_buckets = vec![0.0; before.as_ref().map_or(0, |b| b.2)];
    let mut prev_cost = 0.0;
    let mut prev_savings = 0.0;
    let mut older = false;

    for s in sessions {
        if s.usage.is_empty() {
            continue;
        }
        let agent = usage_agent(&s.agent);
        let shown = !hidden.contains(&agent);
        let own = agents.entry(agent.clone()).or_insert_with(|| AgentAcc {
            priced: 0,
            unpriced: 0,
            cost: 0.0,
            savings: 0.0,
            series: vec![0.0; n],
            savings_series: vec![0.0; n],
            previous: 0.0,
            older: false,
        });
        for slot in &s.usage {
            let name = slot.model.as_deref().unwrap_or("");
            let hit = if let Some(hit) = matches.get(name) {
                *hit
            } else {
                let hit = book.resolve(name);
                matches.insert(name.to_owned(), hit);
                hit
            };
            let tokens = Count::All.of(&slot.tokens);
            let priced = hit.map(|m| price(&slot.tokens, m));

            let Some(i) = layout.index(tz, slot.start_ms, n) else {
                if slot.start_ms >= period_start {
                    continue;
                }
                own.older = true;
                older |= shown;
                let Some(((a, b), prev_layout, len)) = &before else {
                    continue;
                };
                if !(*a..*b).contains(&slot.start_ms) {
                    continue;
                }
                let (cost, saved) = priced.map_or((0.0, 0.0), |(c, s)| (c.total(), s));
                own.previous += cost;
                if shown {
                    prev_cost += cost;
                    prev_savings += saved;
                    if let Some(v) = prev_layout
                        .index(tz, slot.start_ms, *len)
                        .and_then(|j| prev_buckets.get_mut(j))
                    {
                        *v += cost;
                    }
                }
                continue;
            };

            match priced {
                Some((cost, saved)) => {
                    own.priced = own.priced.saturating_add(tokens);
                    own.cost += cost.total();
                    own.savings += saved;
                    if let Some(v) = own.series.get_mut(i) {
                        *v += cost.total();
                    }
                    if let Some(v) = own.savings_series.get_mut(i) {
                        *v += saved;
                    }
                }
                None => own.unpriced = own.unpriced.saturating_add(tokens),
            }
            if !shown {
                continue;
            }
            let key = hit.map_or_else(|| name.to_owned(), |m| m.key.to_owned());
            let model = models.entry(key.clone()).or_default();
            *model.names.entry(name.to_owned()).or_default() += tokens;
            *model.agents.entry(agent.clone()).or_default() += tokens;
            model.tokens = model.tokens.saturating_add(tokens);
            let Some(bucket) = buckets.get_mut(i) else {
                continue;
            };
            if let Some((cost, saved)) = priced {
                model.cost += cost.total();
                model.savings += saved;
                bucket.cost.add(&cost);
                bucket.savings += saved;
                bucket.priced = bucket.priced.saturating_add(tokens);
                let a = bucket.agents.entry(agent.clone()).or_default();
                a.0 += cost.total();
                a.1 += saved;
                *bucket.models.entry(key).or_default() += cost.total();
                total.add(&cost);
                savings += saved;
                priced_tokens = priced_tokens.saturating_add(tokens);
            } else {
                model.unpriced = Some(unpriced_reason(name));
                bucket.unpriced = bucket.unpriced.saturating_add(tokens);
                unpriced_tokens = unpriced_tokens.saturating_add(tokens);
            }
        }
    }

    let previous = before
        .filter(|_| older)
        .map(|((a, b), _, _)| PreviousPrices {
            start_ms: a,
            end_ms: b,
            cost: prev_cost,
            cache_savings: prev_savings,
            buckets: prev_buckets,
        });
    let has_before = previous_span.is_some();

    let mut agent_list: Vec<AgentPrices> = agents
        .into_iter()
        .map(|(agent, a)| AgentPrices {
            label: usage_label(&agent),
            agent,
            priced_tokens: a.priced,
            unpriced_tokens: a.unpriced,
            cost: a.cost,
            cache_savings: a.savings,
            series: a.series,
            savings_series: a.savings_series,
            previous: (has_before && a.older).then_some(a.previous),
        })
        .collect();
    agent_list.sort_by(|a, b| vendor_order(&a.agent, &b.agent));

    let mut model_list: Vec<ModelPrices> = models
        .into_iter()
        .map(|(key, m)| {
            let mut used: Vec<Agent> = m.agents.keys().cloned().collect();
            used.sort_by(vendor_order);
            ModelPrices {
                model: most_name(&m.names).unwrap_or_default(),
                unpriced: m.unpriced,
                tokens: m.tokens,
                cost: m.cost,
                cache_savings: m.savings,
                lead: lead_agent(&m.agents),
                agents: used,
                key,
            }
        })
        .collect();
    model_list.sort_by(|a, b| {
        b.cost
            .total_cmp(&a.cost)
            .then_with(|| b.tokens.cmp(&a.tokens))
            .then_with(|| a.key.cmp(&b.key))
    });

    PriceDetail {
        step: layout.step(),
        buckets: buckets
            .into_iter()
            .enumerate()
            .map(|(i, b)| {
                let mut agents: Vec<AgentAmount> = b
                    .agents
                    .into_iter()
                    .map(|(agent, (cost, cache_savings))| AgentAmount {
                        agent,
                        cost,
                        cache_savings,
                    })
                    .collect();
                agents.sort_by(|a, b| vendor_order(&a.agent, &b.agent));
                let mut models: Vec<ModelAmount> = b
                    .models
                    .into_iter()
                    .map(|(key, cost)| ModelAmount { key, cost })
                    .collect();
                models.sort_by(|a, b| b.cost.total_cmp(&a.cost).then_with(|| a.key.cmp(&b.key)));
                PricedBucket {
                    start_ms: layout.start_ms(tz, i),
                    current: now_index == Some(i),
                    cost: b.cost,
                    cache_savings: b.savings,
                    priced_tokens: b.priced,
                    unpriced_tokens: b.unpriced,
                    agents,
                    models,
                }
            })
            .collect(),
        cost: total,
        cache_savings: savings,
        priced_tokens,
        unpriced_tokens,
        previous,
        agents: agent_list,
        models: model_list,
    }
}

/// The estimate and cache savings of `tokens` at a match's base rates.
fn price(tokens: &TokenTotals, m: Match<'_>) -> (Cost, f64) {
    (
        cost_of(tokens, &m.rates.rates),
        cache_savings(tokens, &m.rates.rates),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use super::*;
    use crate::model::SlotSink;
    use crate::pricing::{ModelRates, RateTable, Rates};

    /// 2026-10-03T00:00:00Z, a Saturday.
    const OCT_3: u64 = 1_790_985_600_000;
    const DAY: u64 = 24 * HOUR_MS;

    /// Hand-written rates; the numbers are made up.
    fn table() -> RateTable {
        let mut models = BTreeMap::new();
        models.insert(
            "claude-sonnet-9-9".to_owned(),
            ModelRates {
                provider: "anthropic".into(),
                rates: Rates {
                    input: 3e-6,
                    output: 15e-6,
                    cache_read: Some(3e-7),
                    cache_write_5m: Some(3.75e-6),
                    cache_write_1h: None,
                },
                tiers: Vec::new(),
            },
        );
        models.insert(
            "gpt-9-sol".to_owned(),
            ModelRates {
                provider: "openai".into(),
                rates: Rates {
                    input: 2e-6,
                    output: 1e-5,
                    cache_read: Some(2e-7),
                    cache_write_5m: None,
                    cache_write_1h: None,
                },
                tiers: Vec::new(),
            },
        );
        RateTable {
            version: 1,
            source: "test".into(),
            fetched_ms: 1,
            models,
        }
    }

    fn t(input: u64, output: u64, cache_read: u64, cache_write: u64) -> TokenTotals {
        TokenTotals {
            input,
            cache_read,
            cache_write,
            output,
            reasoning: 0,
        }
    }

    fn session(agent: Agent, id: &str, uses: &[(u64, Option<&str>, TokenTotals)]) -> Session {
        let mut s = Session::new(agent, id.into(), PathBuf::from(id));
        let mut sink = SlotSink::default();
        for (at, model, tokens) in uses {
            sink.add(*at, *model, tokens);
        }
        s.usage = sink.into_slots();
        s
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
    }

    fn sessions() -> Vec<Session> {
        vec![
            session(
                Agent::ClaudeCode,
                "a",
                &[
                    // $3 input + $1.50 output + $0.60 cache reads = $5.10; saved $5.40.
                    (
                        OCT_3 + HOUR_MS,
                        Some("claude-sonnet-9-9"),
                        t(1_000_000, 100_000, 2_000_000, 0),
                    ),
                    (OCT_3 + HOUR_MS, Some("<synthetic>"), t(10, 0, 0, 0)),
                    // The period before: $3.
                    (
                        OCT_3 - 8 * DAY,
                        Some("claude-sonnet-9-9-20260101"),
                        t(1_000_000, 0, 0, 0),
                    ),
                ],
            ),
            // $1 input + $0.50 output, yesterday.
            session(
                Agent::Codex,
                "c",
                &[(OCT_3 - DAY, Some("gpt-9-sol"), t(500_000, 50_000, 0, 0))],
            ),
            session(
                Agent::Cursor,
                "u",
                &[
                    (OCT_3, Some("auto"), t(1_000, 0, 0, 0)),
                    (OCT_3, None, t(5, 0, 0, 0)),
                ],
            ),
        ]
    }

    fn options(span: Span, hidden: &[Agent]) -> PriceOptions {
        PriceOptions {
            span,
            hidden: hidden.to_vec(),
        }
    }

    #[test]
    fn days_split_cost_by_agent_model_and_kind() {
        let table = table();
        let book = PriceBook::new(&table);
        let now = OCT_3 + 12 * HOUR_MS;
        let d = price_detail_utc(&sessions(), &options(Span::Days(7), &[]), &book, now);
        assert_eq!(d.step, Step::Day);
        assert_eq!(d.buckets.len(), 7);
        assert!(close(d.cost.total(), 6.6));
        assert!(close(d.cost.input, 4.0));
        assert!(close(d.cost.output, 2.0));
        assert!(close(d.cost.cache_read, 0.6));
        assert!(close(d.cache_savings, 5.4));
        assert_eq!(d.priced_tokens, 3_100_000 + 550_000);
        assert_eq!(d.unpriced_tokens, 1_015);

        let today = &d.buckets[6];
        assert!(today.current);
        assert!(close(today.cost.total(), 5.1));
        assert_eq!(today.unpriced_tokens, 1_015);
        assert_eq!(today.agents.len(), 1, "agents with an estimate only");
        assert_eq!(today.models[0].key, "claude-sonnet-9-9");
        assert!(close(d.buckets[5].agents[0].cost, 1.5));
        assert_eq!(d.buckets[5].agents[0].agent, Agent::Codex);

        let before = d.previous.as_ref().unwrap();
        assert!(close(before.cost, 3.0));
        assert_eq!(before.buckets.len(), 7);
        // 13 days back is the first; 8 days back is its sixth day.
        assert!(close(before.buckets[5], 3.0));
        assert_eq!(before.end_ms, OCT_3 - 6 * DAY);

        let labels: Vec<&str> = d.agents.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["Claude Code", "Codex", "Cursor"]);
        assert_eq!(d.agents[0].previous, Some(3.0));
        assert_eq!(d.agents[1].previous, None, "nothing older on disk");
        assert!(close(d.agents[1].series[5], 1.5));
        assert_eq!(d.agents[2].unpriced_tokens, 1_005);
        assert!(close(d.agents[2].cost, 0.0));

        let keys: Vec<&str> = d.models.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(
            keys,
            ["claude-sonnet-9-9", "gpt-9-sol", "auto", "<synthetic>", ""]
        );
        assert_eq!(d.models[0].unpriced, None);
        assert_eq!(d.models[2].unpriced, Some(Unpriced::Alias));
        assert_eq!(d.models[2].lead, Some(Agent::Cursor));
        assert_eq!(d.models[3].unpriced, Some(Unpriced::NotAModel));
        assert_eq!(d.models[4].unpriced, Some(Unpriced::NoModel));
    }

    #[test]
    fn dated_names_share_their_rate_key() {
        let table = table();
        let book = PriceBook::new(&table);
        let now = OCT_3 + 12 * HOUR_MS;
        let s = [session(
            Agent::ClaudeCode,
            "a",
            &[
                (
                    OCT_3,
                    Some("claude-sonnet-9-9-20260101"),
                    t(1_000_000, 0, 0, 0),
                ),
                (OCT_3, Some("claude-sonnet-9-9"), t(10, 0, 0, 0)),
            ],
        )];
        let d = price_detail_utc(&s, &options(Span::Days(1), &[]), &book, now);
        assert_eq!(d.models.len(), 1);
        assert_eq!(d.models[0].model, "claude-sonnet-9-9-20260101");
        assert_eq!(d.previous, None, "nothing older than the period");
    }

    #[test]
    fn hidden_agents_keep_their_own_row_only() {
        let table = table();
        let book = PriceBook::new(&table);
        let now = OCT_3 + 12 * HOUR_MS;
        let mut s = sessions();
        s.push(session(
            Agent::Antigravity,
            "g",
            &[(OCT_3, Some("gpt-9-sol"), t(1_000_000, 0, 0, 0))],
        ));
        let d = price_detail_utc(
            &s,
            &options(Span::Days(7), &[Agent::Codex, Agent::GeminiCli]),
            &book,
            now,
        );
        assert!(close(d.cost.total(), 5.1));
        assert!(d.buckets[5].agents.is_empty());
        assert!(d.models.iter().all(|m| m.key != "gpt-9-sol"));
        let codex = d.agents.iter().find(|a| a.agent == Agent::Codex).unwrap();
        assert!(close(codex.cost, 1.5));
        let gemini = d
            .agents
            .iter()
            .find(|a| a.agent == Agent::GeminiCli)
            .unwrap();
        assert!(close(gemini.cost, 2.0), "Antigravity counts as Gemini");
    }

    #[test]
    fn day_hours_run_from_midnight_to_the_current_hour() {
        let table = table();
        let book = PriceBook::new(&table);
        let now = OCT_3 + 12 * HOUR_MS + 30 * 60_000;
        let s = [session(
            Agent::ClaudeCode,
            "a",
            &[
                (
                    OCT_3 + 12 * HOUR_MS + 5 * 60_000,
                    Some("claude-sonnet-9-9"),
                    t(1_000_000, 0, 0, 0),
                ),
                (
                    OCT_3 - 8 * DAY + 3 * HOUR_MS,
                    Some("claude-sonnet-9-9"),
                    t(2_000_000, 0, 0, 0),
                ),
            ],
        )];
        let d = price_detail_utc(&s, &options(Span::DayHours(7), &[]), &book, now);
        assert_eq!(d.step, Step::Hour);
        assert_eq!(d.buckets.len(), 6 * 24 + 13);
        assert_eq!(d.buckets[0].start_ms, OCT_3 - 6 * DAY);
        let last = d.buckets.last().unwrap();
        assert!(last.current);
        assert_eq!(last.start_ms, OCT_3 + 12 * HOUR_MS);
        assert!(close(last.cost.total(), 3.0));
        let before = d.previous.unwrap();
        assert_eq!(before.buckets.len(), 7 * 24);
        assert!(close(before.buckets[5 * 24 + 3], 6.0));
        assert!(close(before.cost, 6.0));
    }
}
