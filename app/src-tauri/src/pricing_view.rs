//! Opt-in API-price estimates for the Usage view (Settings → Prices, or the Prices
//! button in Usage; off by default).
//!
//! The rates are LiteLLM's public table, fetched by `yardmaster_agents::pricing` only
//! while prices are on: once when the user turns them on, on a click ("Update prices"),
//! and in the background at most once a day, never under the Manual refresh setting.
//! Turning prices off stops every fetch and every estimate; the stored rate table stays
//! (it holds public list prices, nothing about the user) and is replaced by the next
//! download when prices are turned on again.
//!
//! Costs are computed here from the same sessions and slots as the Usage view each time
//! the view is asked for, and never stored: only the rates are on disk.

// Tauri's command macro requires `State` and `AppHandle` arguments by value.
#![allow(clippy::needless_pass_by_value)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, TryLockError};
use std::thread;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use yardmaster_agents::pricing::{self, Cost, PriceBook, PriceReport, RateTable, Rates};
use yardmaster_core::config::LimitsRefresh;
use yardmaster_core::Agent;

use crate::history::SessionCache;
use crate::poller::{now_ms, Shared};
use crate::sessions::count_label;
use crate::usage_view::{self, UsageRequest};
use crate::util::blocking;

/// Emitted when a fetch starts or ends, so open views reload their status.
pub const EVENT_CHANGED: &str = "prices://changed";
/// The first background check after launch.
const FIRST_CHECK: Duration = Duration::from_secs(90);
/// How often the background thread checks whether a daily fetch is due.
const TICK: Duration = Duration::from_secs(30 * 60);
/// Longer ranges are charted per month.
const MONTHLY_AFTER_DAYS: usize = 62;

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

/// What Settings and the Usage button show about prices.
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
    let enabled = app.state::<Arc<Shared>>().config().app.prices_enabled;
    let state = app.state::<Arc<Prices>>().state();
    let table = stored_table();
    PriceStatus {
        enabled,
        refreshing: state.refreshing,
        error: state.error,
        checked_ms: state.checked_ms,
        fetched_ms: table.as_ref().map(|t| t.fetched_ms),
        entries: table.as_ref().map_or(0, |t| t.models.len()),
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

/// Estimated cost of the Usage view's period and agent, computed now and never stored.
///
/// # Errors
///
/// Returns a message when the blocking task fails to run.
#[tauri::command]
pub async fn get_price_view(app: AppHandle, request: UsageRequest) -> Result<PriceView, String> {
    blocking(move || {
        let enabled = app.state::<Arc<Shared>>().config().app.prices_enabled;
        // Nothing is read or computed while prices are off.
        let Some(table) = enabled.then(stored_table).flatten() else {
            return Ok(PriceView::empty(enabled, request.days));
        };
        let sessions = usage_view::recorded(&app.state::<SessionCache>().get(), now_ms());
        let book = PriceBook::new(&table);
        let report = pricing::price_usage(&sessions, &usage_view::options(&request), &book);
        Ok(view(&report, &table, request.days))
    })
    .await
}

/// The Usage view's price sheet. Every amount is an estimate at API list price, in US
/// dollars; the UI formats them.
#[derive(Debug, Clone, Serialize)]
pub struct PriceView {
    /// Settings → Prices is on.
    pub enabled: bool,
    /// A rate table is stored; without one nothing is priced.
    pub has_rates: bool,
    /// First local day covered (`YYYY-MM-DD`).
    pub from: Option<String>,
    /// Today, local (`YYYY-MM-DD`).
    pub to: String,
    /// The period asked for, in days (0 = everything recorded).
    pub days: u32,
    /// Buckets are months (long periods) instead of days.
    pub monthly: bool,
    /// The estimate for every priced token.
    pub total_usd: f64,
    /// Cache-read tokens × (input rate − cache-read rate): vs. uncached list price.
    pub cache_savings_usd: f64,
    /// The estimate per token kind.
    pub split: PriceSplit,
    /// Tokens of models the table priced.
    pub priced_tokens: u64,
    /// `1.2B`.
    pub priced_tokens_label: String,
    /// Tokens of models it did not (unknown, or no model recorded), left out of every
    /// amount.
    pub unpriced_tokens: u64,
    /// `3.4M`.
    pub unpriced_tokens_label: String,
    /// Per agent, largest estimate first.
    pub agents: Vec<PriceRow>,
    /// Per recorded model, largest estimate first, unpriced last.
    pub models: Vec<PriceRow>,
    /// Per day (or month), oldest first.
    pub buckets: Vec<PriceBucket>,
    /// When the rates were downloaded, milliseconds since the Unix epoch.
    pub fetched_ms: Option<u64>,
    /// Models in the rate table.
    pub entries: usize,
    /// Where the rates come from.
    pub source: String,
}

/// The estimate per token kind, in US dollars.
#[derive(Debug, Clone, Copy, Default, Serialize)]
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

/// Rates in US dollars per million tokens, after the fallbacks (missing cache rates
/// are the input rate; cache writes use the 5-minute rate).
#[derive(Debug, Clone, Copy, Serialize)]
pub struct RatesPerMillion {
    /// Uncached input.
    pub input: f64,
    /// Output.
    pub output: f64,
    /// Cache reads.
    pub cache_read: f64,
    /// Cache writes.
    pub cache_write: f64,
}

impl From<&Rates> for RatesPerMillion {
    fn from(r: &Rates) -> Self {
        Self {
            input: r.input * 1e6,
            output: r.output * 1e6,
            cache_read: r.cache_read_rate() * 1e6,
            cache_write: r.cache_write_rate() * 1e6,
        }
    }
}

/// One agent or model.
#[derive(Debug, Clone, Serialize)]
pub struct PriceRow {
    /// Stable React key.
    pub key: String,
    /// The agent's label, or the model as recorded (empty: no model was recorded).
    pub label: String,
    /// The agent of an agent row.
    pub agent: Option<Agent>,
    /// The agents that used a model, in vendor order (for colour dots).
    pub agents: Vec<Agent>,
    /// Every token of the row, priced or not.
    pub tokens: u64,
    /// `64.0M`.
    pub tokens_label: String,
    /// The estimate; `None` when nothing in the row could be priced (never 0 for an
    /// unknown model).
    pub cost_usd: Option<f64>,
    /// Share of the period's estimate, 0–100.
    pub share: u8,
    /// The row's cache savings.
    pub cache_savings_usd: f64,
    /// Tokens of the row left unpriced.
    pub unpriced_tokens: u64,
    /// `1.2M`; empty when none.
    pub unpriced_tokens_label: String,
    /// The table entry that priced a model.
    pub rate_key: Option<String>,
    /// That entry's rates.
    pub rates: Option<RatesPerMillion>,
}

/// One day or month of the chart.
#[derive(Debug, Clone, Serialize)]
pub struct PriceBucket {
    /// `YYYY-MM-DD`, or `YYYY-MM` when monthly.
    pub date: String,
    /// The estimate for that day or month.
    pub cost_usd: f64,
    /// Length relative to the largest bucket, 0–100.
    pub percent: u8,
    /// Today, or this month.
    pub current: bool,
    /// Tokens left unpriced in it.
    pub unpriced_tokens: u64,
}

impl PriceView {
    fn empty(enabled: bool, days: u32) -> Self {
        Self {
            enabled,
            has_rates: false,
            from: None,
            to: String::new(),
            days,
            monthly: false,
            total_usd: 0.0,
            cache_savings_usd: 0.0,
            split: PriceSplit::default(),
            priced_tokens: 0,
            priced_tokens_label: count_label(0),
            unpriced_tokens: 0,
            unpriced_tokens_label: String::new(),
            agents: Vec::new(),
            models: Vec::new(),
            buckets: Vec::new(),
            fetched_ms: None,
            entries: 0,
            source: pricing::SOURCE_URL.to_owned(),
        }
    }
}

/// `part` as a share of `whole`, 0–100.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to 0–100 first
fn share(part: f64, whole: f64) -> u8 {
    if whole <= 0.0 || !part.is_finite() || !whole.is_finite() {
        return 0;
    }
    (part / whole * 100.0).round().clamp(0.0, 100.0) as u8
}

fn unpriced_label(tokens: u64) -> String {
    if tokens == 0 {
        String::new()
    } else {
        count_label(tokens)
    }
}

/// The sheet's data from a report; pure, for tests.
fn view(report: &PriceReport, table: &RateTable, days: u32) -> PriceView {
    let total = report.cost.total();
    let agents = report
        .agents
        .iter()
        .map(|a| {
            let tokens = a.priced_tokens.total() + a.unpriced_tokens.total();
            let cost = (a.priced_tokens.total() > 0).then(|| a.cost.total());
            PriceRow {
                key: a.label.clone(),
                label: a.label.clone(),
                agent: Some(a.agent.clone()),
                agents: vec![a.agent.clone()],
                tokens,
                tokens_label: count_label(tokens),
                cost_usd: cost,
                share: share(cost.unwrap_or(0.0), total),
                cache_savings_usd: a.cache_savings,
                unpriced_tokens: a.unpriced_tokens.total(),
                unpriced_tokens_label: unpriced_label(a.unpriced_tokens.total()),
                rate_key: None,
                rates: None,
            }
        })
        .collect();
    let models = report
        .models
        .iter()
        .map(|m| {
            let tokens = m.tokens.total();
            let cost = m.cost.map(|c| c.total());
            let unpriced = if cost.is_some() { 0 } else { tokens };
            PriceRow {
                key: format!("model:{}", m.model),
                label: m.model.clone(),
                agent: None,
                agents: m.agents.clone(),
                tokens,
                tokens_label: count_label(tokens),
                cost_usd: cost,
                share: share(cost.unwrap_or(0.0), total),
                cache_savings_usd: m.cache_savings,
                unpriced_tokens: unpriced,
                unpriced_tokens_label: unpriced_label(unpriced),
                rate_key: m.rate_key.clone(),
                rates: m.rates.as_ref().map(RatesPerMillion::from),
            }
        })
        .collect();
    let monthly = report.days.len() > MONTHLY_AFTER_DAYS;
    let mut grouped: BTreeMap<String, (f64, u64)> = BTreeMap::new();
    for d in &report.days {
        let key = if monthly {
            d.date.get(..7).unwrap_or(&d.date).to_owned()
        } else {
            d.date.clone()
        };
        let entry = grouped.entry(key).or_default();
        entry.0 += d.cost;
        entry.1 = entry.1.saturating_add(d.unpriced_tokens);
    }
    let current = if monthly {
        report.to.get(..7).unwrap_or(&report.to).to_owned()
    } else {
        report.to.clone()
    };
    let max = grouped.values().map(|(c, _)| *c).fold(0.0, f64::max);
    let buckets = grouped
        .into_iter()
        .map(|(date, (cost, unpriced))| PriceBucket {
            current: date == current,
            date,
            cost_usd: cost,
            percent: share(cost, max),
            unpriced_tokens: unpriced,
        })
        .collect();
    let priced = report.priced_tokens.total();
    let unpriced = report.unpriced_tokens.total();
    PriceView {
        enabled: true,
        has_rates: true,
        from: report.from.clone(),
        to: report.to.clone(),
        days,
        monthly,
        total_usd: total,
        cache_savings_usd: report.cache_savings,
        split: PriceSplit::from(&report.cost),
        priced_tokens: priced,
        priced_tokens_label: count_label(priced),
        unpriced_tokens: unpriced,
        unpriced_tokens_label: unpriced_label(unpriced),
        agents,
        models,
        buckets,
        fetched_ms: Some(table.fetched_ms),
        entries: table.models.len(),
        source: table.source.clone(),
    }
}

#[cfg(test)]
mod tests {
    use yardmaster_agents::pricing::{AgentCost, DayCost, ModelCost};
    use yardmaster_agents::TokenTotals;

    use super::*;

    const DAY: u64 = pricing::MAX_AGE_MS;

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

    fn totals(input: u64) -> TokenTotals {
        TokenTotals {
            input,
            ..TokenTotals::default()
        }
    }

    fn table() -> RateTable {
        RateTable {
            version: 1,
            source: pricing::SOURCE_URL.to_owned(),
            fetched_ms: 5,
            models: BTreeMap::new(),
        }
    }

    fn report(days: Vec<DayCost>) -> PriceReport {
        let cost = Cost {
            input: 3.0,
            output: 1.0,
            ..Cost::default()
        };
        PriceReport {
            from: days.first().map(|d| d.date.clone()),
            to: days.last().map(|d| d.date.clone()).unwrap_or_default(),
            cost,
            cache_savings: 0.5,
            priced_tokens: totals(2_000_000),
            unpriced_tokens: totals(1_500),
            days,
            agents: vec![
                AgentCost {
                    agent: Agent::ClaudeCode,
                    label: "Claude Code".to_owned(),
                    cost,
                    cache_savings: 0.5,
                    priced_tokens: totals(2_000_000),
                    unpriced_tokens: TokenTotals::default(),
                },
                AgentCost {
                    agent: Agent::Cursor,
                    label: "Cursor".to_owned(),
                    cost: Cost::default(),
                    cache_savings: 0.0,
                    priced_tokens: TokenTotals::default(),
                    unpriced_tokens: totals(1_500),
                },
            ],
            models: vec![
                ModelCost {
                    model: "claude-x".to_owned(),
                    rate_key: Some("claude-x".to_owned()),
                    rates: Some(Rates {
                        input: 3e-6,
                        output: 1.5e-5,
                        ..Rates::default()
                    }),
                    tokens: totals(2_000_000),
                    cost: Some(cost),
                    cache_savings: 0.5,
                    agents: vec![Agent::ClaudeCode],
                },
                ModelCost {
                    model: "grok-x".to_owned(),
                    rate_key: None,
                    rates: None,
                    tokens: totals(1_500),
                    cost: None,
                    cache_savings: 0.0,
                    agents: vec![Agent::Cursor],
                },
            ],
        }
    }

    fn day(date: &str, cost: f64) -> DayCost {
        DayCost {
            date: date.to_owned(),
            cost,
            priced_tokens: 1,
            unpriced_tokens: 0,
        }
    }

    #[test]
    fn the_view_marks_unpriced_rows_and_scales_days() {
        let v = view(
            &report(vec![day("2026-10-02", 1.0), day("2026-10-03", 3.0)]),
            &table(),
            2,
        );
        assert!(v.enabled && v.has_rates && !v.monthly);
        assert!((v.total_usd - 4.0).abs() < 1e-9);
        assert_eq!(v.priced_tokens_label, "2.0M");
        assert_eq!(v.unpriced_tokens_label, "1.5k");
        assert_eq!(v.agents[0].share, 100);
        assert_eq!(
            v.agents[1].cost_usd, None,
            "only unpriced tokens: no amount"
        );
        assert_eq!(v.agents[1].unpriced_tokens, 1_500);
        assert_eq!(v.models[1].cost_usd, None);
        assert_eq!(v.models[1].share, 0);
        assert_eq!(v.models[1].unpriced_tokens_label, "1.5k");
        let rates = v.models[0].rates.unwrap();
        assert!((rates.input - 3.0).abs() < 1e-9 && (rates.cache_read - 3.0).abs() < 1e-9);
        let pct: Vec<u8> = v.buckets.iter().map(|b| b.percent).collect();
        assert_eq!(pct, vec![33, 100]);
        assert!(v.buckets[1].current && !v.buckets[0].current);
        assert_eq!(v.fetched_ms, Some(5));
    }

    #[test]
    fn long_periods_are_charted_per_month() {
        let mut days = Vec::new();
        for (month, last) in [(8, 31), (9, 30), (10, 3)] {
            for d in 1..=last {
                days.push(day(&format!("2026-{month:02}-{d:02}"), 1.0));
            }
        }
        let v = view(&report(days), &table(), 0);
        assert!(v.monthly);
        let months: Vec<(&str, bool)> = v
            .buckets
            .iter()
            .map(|b| (b.date.as_str(), b.current))
            .collect();
        assert_eq!(
            months,
            vec![("2026-08", false), ("2026-09", false), ("2026-10", true)]
        );
        assert!((v.buckets[0].cost_usd - 31.0).abs() < 1e-9);
    }

    #[test]
    fn shares_are_clamped() {
        assert_eq!(share(1.0, 0.0), 0);
        assert_eq!(share(2.0, 1.0), 100);
        assert_eq!(share(f64::NAN, 1.0), 0);
        assert_eq!(share(1.0, 3.0), 33);
    }
}
