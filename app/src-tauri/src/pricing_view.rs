//! Opt-in API-price estimates for the Usage page (Settings → Prices, or the Prices
//! button in Usage; off by default).
//!
//! The rates are LiteLLM's public table, fetched by `yardmaster_agents::pricing` only
//! while prices are on: once when the user turns them on, on a click ("Update prices"),
//! and in the background at most once a day, never under the Manual refresh setting.
//! Turning prices off stops every fetch and every estimate; the stored rate table stays
//! (it holds public list prices, nothing about the user) and is replaced by the next
//! download when prices are turned on again.
//!
//! Costs are computed by `yardmaster_agents::price_detail` from the same sessions, slots,
//! and buckets as the Usage page each time the Prices page is asked for, and never
//! stored: only the rates are on disk.

// Tauri's command macro requires `State` and `AppHandle` arguments by value.
#![allow(clippy::needless_pass_by_value)]

use std::sync::{Arc, Mutex, PoisonError, TryLockError};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use yardmaster_agents::price_detail::{
    self, AgentPrices, ModelPrices, PriceDetail, PriceOptions, PricedBucket,
};
use yardmaster_agents::pricing::{self, Cost, PriceBook, RateTable, Unpriced};
use yardmaster_agents::usage::usage_agent;
use yardmaster_agents::usage_detail::{Span, Step};
use yardmaster_core::config::LimitsRefresh;
use yardmaster_core::Agent;

use crate::history::SessionCache;
use crate::poller::{now_ms, Shared};
use crate::usage_view;
use crate::util::blocking;

/// Emitted when a fetch starts or ends, so open views reload their status.
pub const EVENT_CHANGED: &str = "prices://changed";
/// The first background check after launch.
const FIRST_CHECK: Duration = Duration::from_secs(90);
/// How often the background thread checks whether a daily fetch is due.
const TICK: Duration = Duration::from_secs(30 * 60);
/// Models the "by model" bars name; the rest are one band.
const CHART_MODELS: usize = 5;

/// The fetch state, shared by the background thread and the commands.
#[derive(Debug, Default)]
pub struct Prices {
    state: Mutex<FetchState>,
    /// Held while a download runs, so a click and the background never fetch twice.
    run: Mutex<()>,
}

#[derive(Debug, Clone, Default)]
struct FetchState {
    refreshing: bool,
    error: Option<String>,
    checked_ms: Option<u64>,
}

/// What Settings, the Usage button, and the Prices page's rates line show.
#[derive(Debug, Clone, Serialize)]
pub struct PriceStatus {
    /// Settings → Prices is on.
    pub enabled: bool,
    /// A download runs now.
    pub refreshing: bool,
    /// Why the last download failed (the last table is kept).
    pub error: Option<String>,
    /// When the last download attempt ended, milliseconds since the Unix epoch.
    pub checked_ms: Option<u64>,
    /// When the stored table was downloaded; none when there is no table.
    pub fetched_ms: Option<u64>,
    /// Models in the stored table.
    pub entries: usize,
    /// Where the rates come from.
    pub source: String,
}

impl Prices {
    fn state(&self) -> FetchState {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn update(&self, f: impl FnOnce(&mut FetchState)) {
        f(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// Download the table now, unless a download already runs (then wait for that one).
    /// Callers check that prices are on.
    fn fetch(&self, app: &AppHandle) {
        let _running = match self.run.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => {
                drop(self.run.lock().unwrap_or_else(PoisonError::into_inner));
                return;
            }
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
        };
        let Some(dir) = yardmaster_core::config::data_dir() else {
            self.update(|s| {
                s.error = Some("No data folder is known on this system.".to_owned());
                s.checked_ms = Some(now_ms());
            });
            changed(app);
            return;
        };
        self.update(|s| s.refreshing = true);
        changed(app);
        let result = pricing::update_rates(&dir, now_ms());
        self.update(|s| {
            s.refreshing = false;
            s.error = result.err();
            s.checked_ms = Some(now_ms());
        });
        changed(app);
    }
}

fn changed(app: &AppHandle) {
    if let Err(e) = app.emit(EVENT_CHANGED, ()) {
        eprintln!("yardmaster: emit {EVENT_CHANGED} failed: {e}");
    }
}

fn stored_table() -> Option<RateTable> {
    yardmaster_core::config::data_dir().and_then(|d| RateTable::load(&d))
}

fn status(app: &AppHandle) -> PriceStatus {
    status_with(app, stored_table().as_ref())
}

/// The status with a table already read (or none, which reports no table).
fn status_with(app: &AppHandle, table: Option<&RateTable>) -> PriceStatus {
    let enabled = app.state::<Arc<Shared>>().config().app.prices_enabled;
    let state = app.state::<Arc<Prices>>().state();
    PriceStatus {
        enabled,
        refreshing: state.refreshing,
        error: state.error,
        checked_ms: state.checked_ms,
        fetched_ms: table.map(|t| t.fetched_ms),
        entries: table.map_or(0, |t| t.models.len()),
        source: pricing::SOURCE_URL.to_owned(),
    }
}

/// True when the background thread should download: prices on, refreshes not Manual,
/// and both the stored table and the last attempt (failed ones included) at least a
/// day old.
fn due(
    enabled: bool,
    refresh: LimitsRefresh,
    fetched_ms: Option<u64>,
    checked_ms: Option<u64>,
    now_ms: u64,
) -> bool {
    let old = |t: Option<u64>| t.is_none_or(|t| now_ms.saturating_sub(t) >= pricing::MAX_AGE_MS);
    enabled && refresh != LimitsRefresh::Manual && old(fetched_ms) && old(checked_ms)
}

/// Start the daily background check. Returns immediately.
pub fn spawn(app: AppHandle) {
    let builder = thread::Builder::new().name("yardmaster-prices".into());
    let started = builder.spawn(move || {
        thread::sleep(FIRST_CHECK);
        loop {
            let settings = app.state::<Arc<Shared>>().config().app;
            let prices = Arc::clone(app.state::<Arc<Prices>>().inner());
            // Read the table only when prices are on.
            if settings.prices_enabled
                && due(
                    true,
                    settings.limits_refresh,
                    stored_table().map(|t| t.fetched_ms),
                    prices.state().checked_ms,
                    now_ms(),
                )
            {
                prices.fetch(&app);
            }
            thread::sleep(TICK);
        }
    });
    if let Err(e) = started {
        eprintln!("yardmaster: could not start the price list worker: {e}");
    }
}

/// Prices' setting, the stored table, and the last download.
#[tauri::command]
pub fn price_status(app: AppHandle) -> PriceStatus {
    status(&app)
}

/// Turn prices on (and download the table at once) or off (no more downloads or
/// estimates; the stored table stays).
///
/// # Errors
///
/// Returns the message when the setting could not be saved.
#[tauri::command]
pub async fn set_prices_enabled(app: AppHandle, enabled: bool) -> Result<PriceStatus, String> {
    blocking(move || {
        let shared = Arc::clone(app.state::<Arc<Shared>>().inner());
        {
            // The same lock as Settings' save, so neither writes over the other.
            let _settings = crate::commands::SETTINGS_LOCK
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            shared.update_config(&app, |c| c.app.prices_enabled = enabled)?;
        }
        if enabled {
            app.state::<Arc<Prices>>().fetch(&app);
        } else {
            changed(&app);
        }
        Ok(status(&app))
    })
    .await
}

/// "Update prices": download the table now. Does nothing while prices are off.
///
/// # Errors
///
/// Returns a message when the blocking task fails to run.
#[tauri::command]
pub async fn refresh_prices(app: AppHandle) -> Result<PriceStatus, String> {
    blocking(move || {
        if app.state::<Arc<Shared>>().config().app.prices_enabled {
            app.state::<Arc<Prices>>().fetch(&app);
        }
        Ok(status(&app))
    })
    .await
}

/// The Prices page's period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PriceRange {
    /// Seven days, today included.
    #[serde(rename = "7d")]
    Days7,
    /// Thirty days.
    #[serde(rename = "30d")]
    Days30,
    /// Ninety days.
    #[serde(rename = "90d")]
    Days90,
}

impl PriceRange {
    fn days(self) -> u32 {
        match self {
            Self::Days7 => 7,
            Self::Days30 => 30,
            Self::Days90 => 90,
        }
    }
}

/// What the Prices page asks for.
#[derive(Debug, Clone, Deserialize)]
pub struct PricePageRequest {
    /// The period.
    pub range: PriceRange,
    /// By hour instead of by day; only for 7 days, ignored otherwise.
    #[serde(default)]
    pub hourly: bool,
    /// Agents left out of every number except their own row.
    #[serde(default)]
    pub hidden: Vec<Agent>,
}

impl PricePageRequest {
    fn hourly(&self) -> bool {
        self.hourly && self.range == PriceRange::Days7
    }

    fn options(&self) -> PriceOptions {
        let days = self.range.days();
        PriceOptions {
            span: if self.hourly() {
                Span::DayHours(days)
            } else {
                Span::Days(days)
            },
            hidden: self.hidden.iter().map(usage_agent).collect(),
        }
    }
}

/// The Prices page for one period, computed now and never stored. Nothing is read or
/// computed while prices are off.
///
/// # Errors
///
/// Returns a message when the blocking task fails to run.
#[tauri::command]
pub async fn get_price_view(
    app: AppHandle,
    request: PricePageRequest,
) -> Result<PriceView, String> {
    blocking(move || {
        let enabled = app.state::<Arc<Shared>>().config().app.prices_enabled;
        let Some(table) = enabled.then(stored_table).flatten() else {
            return Ok(PriceView::empty(&request, status_with(&app, None)));
        };
        let status = status_with(&app, Some(&table));
        let sessions = usage_view::recorded(&app.state::<SessionCache>().get(), now_ms());
        let book = PriceBook::new(&table);
        let detail = price_detail::price_detail(&sessions, &request.options(), &book);
        Ok(view(&detail, &request, status))
    })
    .await
}

/// The Prices page. Every amount is an estimate at API list price, in US dollars, and
/// every share or change a ratio (0.12 = 12 %); the UI only formats them.
#[derive(Debug, Clone, Serialize)]
pub struct PriceView {
    /// Settings → Prices is on.
    pub enabled: bool,
    /// A rate table is stored; without one nothing is priced.
    pub has_rates: bool,
    /// The rates line: the table's age and size, a download running or failed.
    pub status: PriceStatus,
    /// The period.
    pub range: PriceRange,
    /// Its length in days.
    pub days: u32,
    /// Buckets are hours (7 days only).
    pub hourly: bool,
    /// What a bucket is.
    pub step: Step,
    /// The estimate for every priced token of the agents shown.
    pub total_usd: f64,
    /// Cache-read tokens × (input rate − cache-read rate), already in the estimate.
    pub cache_savings_usd: f64,
    /// The same tokens at the uncached list price (estimate + savings).
    pub list_usd: f64,
    /// Savings as a share of `list_usd`; none without priced tokens.
    pub savings_share: Option<f64>,
    /// The estimate per token kind.
    pub split: PriceSplit,
    /// Tokens with a rate, every kind.
    pub priced_tokens: u64,
    /// Tokens without one, left out of every amount (never counted as $0).
    pub unpriced_tokens: u64,
    /// Unpriced tokens as a share of every token in the period.
    pub unpriced_share: f64,
    /// The period of the same length before; none when nothing on disk is older.
    pub previous: Option<PricePrevious>,
    /// Oldest first; the last holds now.
    pub buckets: Vec<PriceBucket>,
    /// The models the "by model" bars name, most dollars first; every bucket's
    /// `models` follows this order.
    pub chart_models: Vec<ChartModel>,
    /// Priced models beyond those, shown as one band.
    pub other_models: usize,
    /// Every agent with tokens on disk, hidden ones included, in vendor order.
    pub agents: Vec<PriceAgent>,
    /// Models without a rate in the period, most tokens first.
    pub unpriced: Vec<UnpricedModel>,
}

/// The estimate per token kind, in US dollars.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct PriceSplit {
    /// Uncached input.
    pub input_usd: f64,
    /// Output, reasoning included.
    pub output_usd: f64,
    /// Cache reads.
    pub cache_read_usd: f64,
    /// Cache writes (at the 5-minute rate).
    pub cache_write_usd: f64,
}

impl From<&Cost> for PriceSplit {
    fn from(c: &Cost) -> Self {
        Self {
            input_usd: c.input,
            output_usd: c.output,
            cache_read_usd: c.cache_read,
            cache_write_usd: c.cache_write,
        }
    }
}

/// The period before.
#[derive(Debug, Clone, Serialize)]
pub struct PricePrevious {
    /// Its first moment, milliseconds since the Unix epoch.
    pub from_ms: u64,
    /// Where it ends (this period's start), exclusive.
    pub to_ms: u64,
    /// Its estimate.
    pub total_usd: f64,
    /// Its cache savings.
    pub cache_savings_usd: f64,
    /// This period against it; none when it priced nothing.
    pub change: Option<f64>,
    /// Per bucket of the same step, oldest first.
    pub buckets: Vec<PreviousBucket>,
}

/// One bucket of the period before.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PreviousBucket {
    /// Its estimate.
    pub cost_usd: f64,
    /// The running total up to and with it.
    pub cumulative_usd: f64,
}

/// One hour or day.
#[derive(Debug, Clone, Serialize)]
pub struct PriceBucket {
    /// Local start, milliseconds since the Unix epoch.
    pub start_ms: u64,
    /// The bucket holding now.
    pub current: bool,
    /// The estimate.
    pub cost_usd: f64,
    /// Per token kind.
    pub split: PriceSplit,
    /// Cache savings.
    pub cache_savings_usd: f64,
    /// At the uncached list price (estimate + savings).
    pub list_usd: f64,
    /// The period's running total up to and with it.
    pub cumulative_usd: f64,
    /// The bucket at the same place in the period before; none without one.
    pub previous_usd: Option<f64>,
    /// Tokens without a rate.
    pub unpriced_tokens: u64,
    /// Per agent with an estimate, in vendor order.
    pub agents: Vec<AgentUsd>,
    /// Per [`PriceView::chart_models`], in that order.
    pub models: Vec<f64>,
    /// Every other priced model.
    pub other_models_usd: f64,
}

/// One agent's estimate in a bucket.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentUsd {
    /// The agent (Antigravity counts as Gemini CLI).
    pub agent: Agent,
    /// Its estimate.
    pub cost_usd: f64,
    /// Its cache savings.
    pub cache_savings_usd: f64,
}

/// A model the bars name.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChartModel {
    /// The rate key (stable React key).
    pub key: String,
    /// The recorded name with the most tokens.
    pub label: String,
    /// The agent with the most tokens on it: the colour's hue.
    pub lead: Option<Agent>,
    /// 0 for the lead agent's largest model, 1–3 for the next (a lighter mix).
    pub shade: u8,
}

/// One agent over the period.
#[derive(Debug, Clone, Serialize)]
pub struct PriceAgent {
    /// The agent (Antigravity counts as Gemini CLI).
    pub agent: Agent,
    /// "Claude Code", "Gemini".
    pub label: String,
    /// Left out of every other number.
    pub hidden: bool,
    /// Every token in the period, priced or not.
    pub tokens: u64,
    /// Tokens without a rate.
    pub unpriced_tokens: u64,
    /// The estimate; none when nothing it used has a rate (never $0 for that).
    pub cost_usd: Option<f64>,
    /// Cache savings.
    pub cache_savings_usd: f64,
    /// Its estimate in the period before; none without one.
    pub previous_usd: Option<f64>,
    /// This period against that; none when it priced nothing then.
    pub change: Option<f64>,
    /// The estimate per bucket.
    pub series: Vec<f64>,
    /// Cache savings per bucket.
    pub savings_series: Vec<f64>,
}

/// A model without a rate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UnpricedModel {
    /// Stable React key: the recorded name (empty when none was recorded).
    pub key: String,
    /// The recorded name; empty when none was.
    pub model: String,
    /// Why it has no rate.
    pub reason: Unpriced,
    /// The agents that used it, in vendor order.
    pub agents: Vec<Agent>,
    /// Its tokens, every kind.
    pub tokens: u64,
}

impl PriceView {
    fn empty(request: &PricePageRequest, status: PriceStatus) -> Self {
        Self {
            enabled: status.enabled,
            has_rates: false,
            status,
            range: request.range,
            days: request.range.days(),
            hourly: request.hourly(),
            step: if request.hourly() {
                Step::Hour
            } else {
                Step::Day
            },
            total_usd: 0.0,
            cache_savings_usd: 0.0,
            list_usd: 0.0,
            savings_share: None,
            split: PriceSplit::default(),
            priced_tokens: 0,
            unpriced_tokens: 0,
            unpriced_share: 0.0,
            previous: None,
            buckets: Vec::new(),
            chart_models: Vec::new(),
            other_models: 0,
            agents: Vec::new(),
            unpriced: Vec::new(),
        }
    }
}

/// `now` against `before` as a ratio; none when `before` is not positive.
fn change(now: f64, before: f64) -> Option<f64> {
    (before > 0.0 && now.is_finite()).then(|| (now - before) / before)
}

#[allow(clippy::cast_precision_loss)] // token counts stay far below 2^52
fn ratio(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64
    }
}

/// The priced models the bars name, most dollars first; a model's shade counts the
/// larger ones of the same lead agent before it.
fn chart_models(models: &[ModelPrices]) -> Vec<ChartModel> {
    let mut out: Vec<ChartModel> = Vec::new();
    for m in models
        .iter()
        .filter(|m| m.unpriced.is_none())
        .take(CHART_MODELS)
    {
        let before = out.iter().filter(|c| c.lead == m.lead).count();
        out.push(ChartModel {
            key: m.key.clone(),
            label: m.model.clone(),
            lead: m.lead.clone(),
            shade: u8::try_from(before.min(3)).unwrap_or(3),
        });
    }
    out
}

/// One bucket of the page, with the period's running total up to it and the bucket at
/// the same place in the period before.
fn bucket(
    b: &PricedBucket,
    chart_models: &[ChartModel],
    cumulative_usd: f64,
    previous_usd: Option<f64>,
) -> PriceBucket {
    let cost = b.cost.total();
    let models: Vec<f64> = chart_models
        .iter()
        .map(|c| {
            b.models
                .iter()
                .find(|m| m.key == c.key)
                .map_or(0.0, |m| m.cost)
        })
        .collect();
    let named: f64 = models.iter().sum();
    let all_models: f64 = b.models.iter().map(|m| m.cost).sum();
    PriceBucket {
        start_ms: b.start_ms,
        current: b.current,
        cost_usd: cost,
        split: PriceSplit::from(&b.cost),
        cache_savings_usd: b.cache_savings,
        list_usd: cost + b.cache_savings,
        cumulative_usd,
        previous_usd,
        unpriced_tokens: b.unpriced_tokens,
        agents: b
            .agents
            .iter()
            .map(|a| AgentUsd {
                agent: a.agent.clone(),
                cost_usd: a.cost,
                cache_savings_usd: a.cache_savings,
            })
            .collect(),
        models,
        other_models_usd: (all_models - named).max(0.0),
    }
}

fn agent_row(a: &AgentPrices, hidden: bool) -> PriceAgent {
    PriceAgent {
        agent: a.agent.clone(),
        label: a.label.clone(),
        hidden,
        tokens: a.priced_tokens.saturating_add(a.unpriced_tokens),
        unpriced_tokens: a.unpriced_tokens,
        cost_usd: (a.priced_tokens > 0).then_some(a.cost),
        cache_savings_usd: a.cache_savings,
        previous_usd: a.previous,
        change: a.previous.and_then(|p| change(a.cost, p)),
        series: a.series.clone(),
        savings_series: a.savings_series.clone(),
    }
}

/// The page from a detail; pure, for tests.
fn view(detail: &PriceDetail, request: &PricePageRequest, status: PriceStatus) -> PriceView {
    let hidden: Vec<Agent> = request.hidden.iter().map(usage_agent).collect();
    let total = detail.cost.total();
    let list = total + detail.cache_savings;

    let priced = detail
        .models
        .iter()
        .filter(|m| m.unpriced.is_none())
        .count();
    let chart_models = chart_models(&detail.models);

    let previous = detail.previous.as_ref().map(|p| {
        let mut running = 0.0;
        PricePrevious {
            from_ms: p.start_ms,
            to_ms: p.end_ms,
            total_usd: p.cost,
            cache_savings_usd: p.cache_savings,
            change: change(total, p.cost),
            buckets: p
                .buckets
                .iter()
                .map(|&cost_usd| {
                    running += cost_usd;
                    PreviousBucket {
                        cost_usd,
                        cumulative_usd: running,
                    }
                })
                .collect(),
        }
    });

    let mut running = 0.0;
    let buckets = detail
        .buckets
        .iter()
        .enumerate()
        .map(|(i, b)| {
            running += b.cost.total();
            let before = previous
                .as_ref()
                .and_then(|p| p.buckets.get(i))
                .map(|p| p.cost_usd);
            bucket(b, &chart_models, running, before)
        })
        .collect();

    let agents = detail
        .agents
        .iter()
        .map(|a| agent_row(a, hidden.contains(&a.agent)))
        .collect();

    let mut unpriced: Vec<UnpricedModel> = detail
        .models
        .iter()
        .filter_map(|m| {
            Some(UnpricedModel {
                key: m.key.clone(),
                model: m.model.clone(),
                reason: m.unpriced?,
                agents: m.agents.clone(),
                tokens: m.tokens,
            })
        })
        .collect();
    unpriced.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.key.cmp(&b.key)));

    PriceView {
        enabled: true,
        has_rates: true,
        status,
        range: request.range,
        days: request.range.days(),
        hourly: request.hourly(),
        step: detail.step,
        total_usd: total,
        cache_savings_usd: detail.cache_savings,
        list_usd: list,
        savings_share: (list > 0.0).then(|| detail.cache_savings / list),
        split: PriceSplit::from(&detail.cost),
        priced_tokens: detail.priced_tokens,
        unpriced_tokens: detail.unpriced_tokens,
        unpriced_share: ratio(
            detail.unpriced_tokens,
            detail.priced_tokens.saturating_add(detail.unpriced_tokens),
        ),
        previous,
        buckets,
        other_models: priced.saturating_sub(chart_models.len()),
        chart_models,
        agents,
        unpriced,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use yardmaster_agents::price_detail::price_detail_utc;
    use yardmaster_agents::pricing::{ModelRates, Rates};
    use yardmaster_agents::{Session, TokenTotals, UsageSlot};

    use super::*;

    const DAY: u64 = pricing::MAX_AGE_MS;
    const HOUR: u64 = 3_600_000;
    /// 2026-10-03T00:00:00Z, a Saturday.
    const OCT_3: u64 = 1_790_985_600_000;

    #[test]
    fn the_background_fetch_runs_at_most_daily_and_never_under_manual() {
        let now = 10 * DAY;
        let five = LimitsRefresh::FiveMinutes;
        assert!(due(true, five, None, None, now));
        assert!(!due(false, five, None, None, now), "prices off");
        assert!(!due(true, LimitsRefresh::Manual, None, None, now), "Manual");
        assert!(
            !due(true, five, Some(now - DAY / 2), None, now),
            "fresh table"
        );
        assert!(due(true, five, Some(now - DAY), None, now));
        assert!(
            !due(true, five, None, Some(now - 60_000), now),
            "a failed attempt an hour ago is not retried"
        );
        assert!(due(true, five, Some(now - 2 * DAY), Some(now - DAY), now));
    }

    fn rates(input: f64, output: f64, cache_read: Option<f64>) -> ModelRates {
        ModelRates {
            provider: "test".into(),
            rates: Rates {
                input,
                output,
                cache_read,
                cache_write_5m: None,
                cache_write_1h: None,
            },
            tiers: Vec::new(),
        }
    }

    /// Hand-written rates; the numbers are made up.
    fn table() -> RateTable {
        let mut models = BTreeMap::new();
        models.insert("claude-a".to_owned(), rates(3e-6, 15e-6, Some(3e-7)));
        models.insert("claude-b".to_owned(), rates(1e-6, 5e-6, None));
        models.insert("gpt-a".to_owned(), rates(2e-6, 1e-5, None));
        for k in ["m1", "m2", "m3", "m4"] {
            models.insert(k.to_owned(), rates(1e-6, 1e-6, None));
        }
        RateTable {
            version: 1,
            source: pricing::SOURCE_URL.to_owned(),
            fetched_ms: 5,
            models,
        }
    }

    fn input(n: u64) -> TokenTotals {
        TokenTotals {
            input: n,
            ..TokenTotals::default()
        }
    }

    fn session(agent: Agent, id: &str, slots: &[(u64, &str, TokenTotals)]) -> Session {
        let mut s = Session::new(agent, id.into(), PathBuf::from(id));
        s.usage = slots
            .iter()
            .map(|(at, model, tokens)| UsageSlot {
                start_ms: *at,
                model: (!model.is_empty()).then(|| (*model).to_owned()),
                tokens: *tokens,
            })
            .collect();
        s
    }

    fn status() -> PriceStatus {
        PriceStatus {
            enabled: true,
            refreshing: false,
            error: None,
            checked_ms: None,
            fetched_ms: Some(5),
            entries: 7,
            source: pricing::SOURCE_URL.to_owned(),
        }
    }

    fn request(range: PriceRange, hourly: bool, hidden: &[Agent]) -> PricePageRequest {
        PricePageRequest {
            range,
            hourly,
            hidden: hidden.to_vec(),
        }
    }

    fn build(sessions: &[Session], req: &PricePageRequest) -> PriceView {
        let table = table();
        let book = PriceBook::new(&table);
        let detail = price_detail_utc(sessions, &req.options(), &book, OCT_3 + 12 * HOUR);
        view(&detail, req, status())
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn sessions() -> Vec<Session> {
        let cached = TokenTotals {
            input: 1_000_000,
            cache_read: 1_000_000,
            ..TokenTotals::default()
        };
        vec![
            session(
                Agent::ClaudeCode,
                "a",
                &[
                    // $3 + $0.30 cache reads; saved $2.70.
                    (OCT_3, "claude-a", cached),
                    // $1, yesterday.
                    (OCT_3 - DAY, "claude-b", input(1_000_000)),
                    // The period before: $4.
                    (OCT_3 - 9 * DAY, "claude-b", input(4_000_000)),
                    (OCT_3, "<synthetic>", input(300)),
                ],
            ),
            session(
                Agent::Codex,
                "c",
                &[(OCT_3, "gpt-a", input(500_000)), (OCT_3, "", input(100))],
            ),
            session(Agent::Cursor, "u", &[(OCT_3, "auto", input(600))]),
        ]
    }

    #[test]
    fn the_page_totals_compare_and_split() {
        let v = build(&sessions(), &request(PriceRange::Days7, false, &[]));
        assert!(v.enabled && v.has_rates && !v.hourly);
        assert_eq!((v.days, v.step), (7, Step::Day));
        assert!(close(v.total_usd, 5.3));
        assert!(close(v.cache_savings_usd, 2.7));
        assert!(close(v.list_usd, 8.0));
        assert!(close(v.savings_share.unwrap(), 2.7 / 8.0));
        assert!(close(v.split.cache_read_usd, 0.3));
        assert_eq!(v.unpriced_tokens, 1_000);
        assert!(close(v.unpriced_share, 1_000.0 / 3_501_000.0));

        let before = v.previous.as_ref().unwrap();
        assert!(close(before.total_usd, 4.0));
        assert!(close(before.change.unwrap(), 0.325));
        assert_eq!(before.buckets.len(), 7);
        assert!(close(before.buckets[6].cumulative_usd, 4.0));

        let today = &v.buckets[6];
        assert!(today.current);
        assert!(close(today.cost_usd, 4.3));
        assert!(close(today.list_usd, 7.0));
        assert!(close(today.cumulative_usd, 5.3));
        assert_eq!(today.previous_usd, Some(0.0));
        assert_eq!(today.unpriced_tokens, 1_000);
        // 9 days back is the fifth day of the period before; nothing sits there now.
        assert!(close(v.buckets[4].previous_usd.unwrap(), 4.0));

        let keys: Vec<&str> = v.chart_models.iter().map(|m| m.key.as_str()).collect();
        // claude-b and gpt-a tie at $1: more tokens first.
        assert_eq!(keys, ["claude-a", "claude-b", "gpt-a"]);
        let shades: Vec<u8> = v.chart_models.iter().map(|m| m.shade).collect();
        assert_eq!(
            shades,
            [0, 1, 0],
            "the second Claude model is a lighter mix"
        );
        assert!(close(today.models[0], 3.3) && close(today.models[2], 1.0));
        assert_eq!(v.other_models, 0);

        let claude = &v.agents[0];
        assert!(close(claude.previous_usd.unwrap(), 4.0));
        assert!(close(claude.change.unwrap(), 0.075));
        assert!(close(claude.savings_series[6], 2.7));
        let cursor = v.agents.iter().find(|a| a.agent == Agent::Cursor).unwrap();
        assert_eq!(cursor.cost_usd, None, "only unpriced tokens: no amount");
        assert_eq!(cursor.tokens, 600);

        let why: Vec<(&str, Unpriced)> = v
            .unpriced
            .iter()
            .map(|u| (u.model.as_str(), u.reason))
            .collect();
        assert_eq!(
            why,
            [
                ("auto", Unpriced::Alias),
                ("<synthetic>", Unpriced::NotAModel),
                ("", Unpriced::NoModel)
            ]
        );
    }

    #[test]
    fn more_than_five_models_fold_into_one_band() {
        let slots: Vec<(u64, &str, TokenTotals)> = ["claude-a", "claude-b", "m1", "m2", "m3", "m4"]
            .iter()
            .zip(1..)
            .map(|(m, n)| (OCT_3, *m, input(n * 1_000_000)))
            .collect();
        let v = build(
            &[session(Agent::OpenCode, "o", &slots)],
            &request(PriceRange::Days30, false, &[]),
        );
        assert_eq!(v.chart_models.len(), 5);
        assert_eq!(v.other_models, 1);
        assert_eq!(v.chart_models[4].shade, 3, "shades stop at the fourth");
        let today = v.buckets.last().unwrap();
        // claude-b at 2M × $1/M is the smallest.
        assert!(close(today.other_models_usd, 2.0));
        assert!(v.previous.is_none(), "nothing older on disk");
    }

    #[test]
    fn hidden_agents_and_hours() {
        let req = request(PriceRange::Days7, true, &[Agent::Codex]);
        let v = build(&sessions(), &req);
        assert!(v.hourly);
        assert_eq!(v.step, Step::Hour);
        assert_eq!(v.buckets.len(), 6 * 24 + 13);
        assert!(close(v.total_usd, 4.3), "Codex left out");
        let codex = v.agents.iter().find(|a| a.agent == Agent::Codex).unwrap();
        assert!(codex.hidden);
        assert!(close(codex.cost_usd.unwrap(), 1.0));
        assert!(v.unpriced.iter().all(|u| !u.agents.contains(&Agent::Codex)));

        // Hours exist only for 7 days.
        let month = build(&sessions(), &request(PriceRange::Days30, true, &[]));
        assert!(!month.hourly);
        assert_eq!(month.buckets.len(), 30);
    }

    #[test]
    fn the_request_reads_like_the_usage_page() {
        let r: PricePageRequest = serde_json::from_str(r#"{"range":"90d"}"#).unwrap();
        assert_eq!(r.range, PriceRange::Days90);
        assert!(!r.hourly && r.hidden.is_empty());
        let r: PricePageRequest =
            serde_json::from_str(r#"{"range":"7d","hourly":true,"hidden":["cursor"]}"#).unwrap();
        assert_eq!(r.options().span, Span::DayHours(7));
        assert!(serde_json::from_str::<PricePageRequest>(r#"{"range":"all"}"#).is_err());
    }

    #[test]
    fn changes_need_a_positive_base() {
        assert_eq!(change(1.0, 0.0), None);
        assert!(close(change(1.5, 1.0).unwrap(), 0.5));
        assert!(close(change(0.5, 1.0).unwrap(), -0.5));
    }
}
