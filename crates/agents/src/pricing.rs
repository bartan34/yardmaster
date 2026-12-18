//! Opt-in API-price estimates for the tokens in Usage. Off by default; nothing here
//! runs unless the user turned prices on (the app's `prices_enabled` setting). The CLI
//! and the MCP server never call it.
//!
//! **Rates.** LiteLLM's public price table ([`SOURCE_URL`], MIT), fetched with one GET
//! through the system-curl helper of [`crate::claude_limits::http`] (`https` only, no
//! redirects, URL and headers on stdin, a timeout, a size cap, no credentials, nothing
//! about the user's usage in the request). A trimmed copy (chat models of the model
//! makers' own APIs and their official clouds, rate fields only) is kept in
//! `data_dir()/pricing/rates.json` with its fetch time and source, written atomically.
//! A file that does not parse is renamed aside (`rates.json.bad`), never deleted. A
//! failed fetch (403, 429, no network) keeps the last table and reports why; nothing
//! retries in a loop.
//!
//! **Costs** are tokens × rate per model and token kind, computed when a view is built
//! and never stored anywhere (not in the ledger, not in `cursor.json`, not in the rate
//! file): only rates are stored. Rules:
//! - cache reads use the cache-read rate, cache writes the 5-minute cache-write rate
//!   (Yardmaster's counts do not tell 5-minute from 1-hour writes); a missing
//!   cache rate falls back to the input rate, so a model without cache pricing is
//!   priced as uncached input, never as free;
//! - reasoning tokens are part of output and are not charged twice;
//! - long-context tiers are stored but not applied: a usage slot sums many requests,
//!   so no single request's prompt size is known, and every token is priced at the
//!   base rate (an estimate that can be low for requests above a tier threshold);
//! - a model the table does not list (or a recorded name that is not a model, such
//!   as `<synthetic>` or a bare family like `opus`) is **unpriced**: `None`, never $0.
//!
//! "Cache savings" are cache-read tokens × (input rate − cache-read rate): what those
//! tokens would have cost as uncached input at list price.
//!
//! The rate fallbacks, the first-party preference for bare-name aliases, and the
//! names that stay unpriced are adapted from T3 Code
//! (<https://github.com/pingdotgg/t3code>, `apps/server/src/usage/usagePricing.ts`,
//! MIT License, Copyright (c) 2026 T3 Tools Inc.).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{Days, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use yardmaster_core::Agent;

use crate::claude_limits::http::{Curl, Http, Request};
use crate::model::{Session, TokenTotals};
use crate::usage::{local_date, selected, usage_agent, usage_label, vendor_order, UsageOptions};

/// Where the rates come from: LiteLLM's price table on GitHub (MIT).
pub const SOURCE_URL: &str =
    "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json";
/// How old a table may get before the background fetch asks for a new one.
pub const MAX_AGE_MS: u64 = 24 * 60 * 60 * 1000;

const DIR: &str = "pricing";
const FILE: &str = "rates.json";
const VERSION: u32 = 1;
/// The published table weighs about 6 MB; anything far larger is not it.
const MAX_DOWNLOAD: u64 = 32 * 1024 * 1024;
/// The trimmed copy weighs well under 1 MB.
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);

/// LiteLLM providers that are the model makers' own APIs: their list price is the one
/// shown, and they win a bare model name over a cloud's copy.
const FIRST_PARTY: &[&str] = &[
    "anthropic",
    "openai",
    "gemini",
    "deepseek",
    "xai",
    "mistral",
    "codestral",
    "moonshot",
    "dashscope",
    "zai",
    "minimax",
    "meta_llama",
];
/// Bedrock's base model ids (`anthropic.claude-…`), without a regional prefix (those
/// carry markups) or a path.
const BEDROCK_VENDORS: &[&str] = &[
    "anthropic.",
    "openai.",
    "meta.",
    "mistral.",
    "deepseek.",
    "qwen.",
    "moonshot.",
    "moonshotai.",
    "google.",
];
/// Bedrock's regional prefixes, looked through when a recorded name carries one.
const REGIONS: &[&str] = &[
    "us-gov.", "us.", "eu.", "apac.", "au.", "jp.", "ca.", "global.",
];
/// Recorded names that are not a model at all: messages an agent wrote itself.
const SYNTHETIC: &[&str] = &["<synthetic>", "synthetic"];
/// Bare family or router names that do not say which model answered.
const ALIASES: &[&str] = &["opus", "sonnet", "haiku", "fable", "auto", "default"];

/// Why a recorded model has no estimate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unpriced {
    /// The agent recorded no model name.
    NoModel,
    /// Not a model: a message the agent wrote itself (`<synthetic>`).
    NotAModel,
    /// A family or router name (`sonnet`, `auto`) that does not say which model
    /// answered.
    Alias,
    /// A model the price table does not name.
    NotListed,
}

/// Why `model` would not price, assuming [`PriceBook::resolve`] found nothing.
#[must_use]
pub fn unpriced_reason(model: &str) -> Unpriced {
    let name = normalize(model);
    let bare = after_slash(&name);
    if bare.is_empty() {
        Unpriced::NoModel
    } else if SYNTHETIC.contains(&bare) {
        Unpriced::NotAModel
    } else if ALIASES.contains(&bare) {
        Unpriced::Alias
    } else {
        Unpriced::NotListed
    }
}
/// Suffixes that name an effort or mode, not another model (`gemini-4-neon-high`,
/// `claude-4.5-sonnet-thinking`); tried only after the full name found nothing.
const EFFORT_SUFFIXES: &[&str] = &[
    "-thinking",
    "-xhigh",
    "-high",
    "-medium",
    "-low",
    "-minimal",
    "-none",
    "-max",
    "-fast",
];

/// Rates in US dollars per token.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Rates {
    /// Uncached input.
    pub input: f64,
    /// Output, reasoning included.
    pub output: f64,
    /// Input served from the prompt cache; the input rate when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    /// Input written to the prompt cache with the 5-minute lifetime; the input rate
    /// when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_5m: Option<f64>,
    /// Input written to the prompt cache with the 1-hour lifetime; the 5-minute rate
    /// when absent. Kept for completeness: recorded counts do not split writes by
    /// lifetime, so costs use the 5-minute rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_1h: Option<f64>,
}

impl Rates {
    /// The cache-read rate, falling back to the input rate.
    #[must_use]
    pub fn cache_read_rate(&self) -> f64 {
        self.cache_read.unwrap_or(self.input)
    }

    /// The cache-write rate used for estimates: the 5-minute rate, falling back to the
    /// input rate.
    #[must_use]
    pub fn cache_write_rate(&self) -> f64 {
        self.cache_write_5m.unwrap_or(self.input)
    }
}

/// Rates for requests whose prompt is larger than `above_tokens`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tier {
    /// The prompt size above which these rates apply, in tokens.
    pub above_tokens: u64,
    /// The rates in that tier.
    pub rates: Rates,
}

/// One model's entry in the trimmed table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRates {
    /// LiteLLM's provider name (`anthropic`, `gemini`, `vertex_ai-anthropic_models`).
    pub provider: String,
    /// The base rates.
    #[serde(flatten)]
    pub rates: Rates,
    /// Long-context tiers, smallest threshold first (stored, not applied; see the
    /// module notes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tiers: Vec<Tier>,
}

/// The trimmed price table as stored in `data_dir()/pricing/rates.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RateTable {
    /// File format version.
    pub version: u32,
    /// Where the rates came from ([`SOURCE_URL`]).
    pub source: String,
    /// When they were fetched, milliseconds since the Unix epoch.
    pub fetched_ms: u64,
    /// Rates per LiteLLM model key, lowercased.
    pub models: BTreeMap<String, ModelRates>,
}

impl RateTable {
    /// Where the table lives under `data_dir`.
    #[must_use]
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(DIR).join(FILE)
    }

    /// The stored table; `None` when there is none, it cannot be read, or it was
    /// written by a newer Yardmaster. A file that does not parse is renamed aside
    /// (`rates.json.bad`, `.bad.1`, …), never deleted.
    #[must_use]
    pub fn load(data_dir: &Path) -> Option<Self> {
        let path = Self::path(data_dir);
        let file = std::fs::File::open(&path).ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).ok()?;
        let parsed = (u64::try_from(bytes.len()).unwrap_or(u64::MAX) <= MAX_FILE_BYTES)
            .then(|| serde_json::from_slice::<Self>(&bytes).ok())
            .flatten();
        match parsed {
            Some(table) if table.version == VERSION => Some(table),
            Some(_) => None,
            None => {
                if let Err(e) = crate::fsutil::set_aside(&path, FILE) {
                    eprintln!("yardmaster: could not set the broken price list aside: {e}");
                }
                None
            }
        }
    }

    /// Store the table under `data_dir`: a temp file in the same folder, then a rename.
    fn save(&self, data_dir: &Path) -> io::Result<()> {
        let path = Self::path(data_dir);
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("the price list path has no folder"))?;
        std::fs::create_dir_all(dir)?;
        let json = serde_json::to_vec(self).map_err(io::Error::other)?;
        let tmp = crate::fsutil::unique_temp_path(dir, FILE);
        crate::claude_limits::write_private(&tmp, &json)?;
        std::fs::rename(&tmp, &path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// The trimmed table from LiteLLM's published JSON: chat models of the model
    /// makers' own APIs (first party), Vertex AI, and Bedrock's base ids, with their
    /// token rates only. Entries without both an input and an output rate are left out
    /// rather than priced low.
    ///
    /// # Errors
    ///
    /// A sentence when the bytes are not JSON or hold no usable entry.
    pub fn from_litellm(bytes: &[u8], fetched_ms: u64) -> Result<Self, String> {
        let doc: Value = serde_json::from_slice(bytes)
            .map_err(|_| "The download was not a price list.".to_owned())?;
        let entries = doc
            .as_object()
            .ok_or_else(|| "The download was not a price list.".to_owned())?;
        let mut models = BTreeMap::new();
        for (name, entry) in entries {
            let Some(entry) = entry.as_object() else {
                continue;
            };
            let key = name.trim().to_ascii_lowercase();
            let provider = entry
                .get("litellm_provider")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if key.is_empty() || source_rank(&key, provider).is_none() {
                continue;
            }
            match entry.get("mode").and_then(Value::as_str) {
                None | Some("chat" | "responses") => {}
                Some(_) => continue,
            }
            let Some(rates) = read_rates(entry, "", None) else {
                continue;
            };
            models.insert(
                key,
                ModelRates {
                    provider: provider.to_owned(),
                    tiers: read_tiers(entry, &rates),
                    rates,
                },
            );
        }
        if models.is_empty() {
            return Err("The download held no model prices.".to_owned());
        }
        Ok(Self {
            version: VERSION,
            source: SOURCE_URL.to_owned(),
            fetched_ms,
            models,
        })
    }
}

/// A finite, non-negative number at `key`.
fn number(entry: &Map<String, Value>, key: &str) -> Option<f64> {
    entry
        .get(key)?
        .as_f64()
        .filter(|v| v.is_finite() && *v >= 0.0)
}

/// The rates whose field names end in `suffix` (`""`, `_above_200k_tokens`); a tier
/// without its own output rate keeps `base`'s.
fn read_rates(entry: &Map<String, Value>, suffix: &str, base: Option<&Rates>) -> Option<Rates> {
    let input = number(entry, &format!("input_cost_per_token{suffix}"))?;
    let output = number(entry, &format!("output_cost_per_token{suffix}"))
        .or_else(|| base.map(|b| b.output))?;
    Some(Rates {
        input,
        output,
        cache_read: number(entry, &format!("cache_read_input_token_cost{suffix}")),
        cache_write_5m: number(entry, &format!("cache_creation_input_token_cost{suffix}")),
        cache_write_1h: number(
            entry,
            &format!("cache_creation_input_token_cost_above_1hr{suffix}"),
        ),
    })
}

/// Tiers from `input_cost_per_token_above_<N>k_tokens` (standard requests only, not the
/// priority or batch variants), smallest threshold first.
fn read_tiers(entry: &Map<String, Value>, base: &Rates) -> Vec<Tier> {
    let mut thresholds: Vec<u64> = entry
        .keys()
        .filter_map(|k| {
            let n = k
                .strip_prefix("input_cost_per_token_above_")?
                .strip_suffix("k_tokens")?;
            (!n.is_empty() && n.len() <= 7 && n.bytes().all(|b| b.is_ascii_digit()))
                .then(|| n.parse::<u64>().ok())
                .flatten()
        })
        .collect();
    thresholds.sort_unstable();
    thresholds.dedup();
    thresholds
        .into_iter()
        .filter_map(|k| {
            let rates = read_rates(entry, &format!("_above_{k}k_tokens"), Some(base))?;
            Some(Tier {
                above_tokens: k.saturating_mul(1000),
                rates,
            })
        })
        .collect()
}

/// How much a source's price counts for a bare model name: the maker's own API (0),
/// Vertex AI (1), Bedrock's base ids (2). `None` for every other source (resellers,
/// regional or government endpoints), which the trimmed table leaves out.
fn source_rank(key: &str, provider: &str) -> Option<u8> {
    if FIRST_PARTY.contains(&provider) {
        Some(0)
    } else if provider.starts_with("vertex_ai") {
        Some(1)
    } else if matches!(provider, "bedrock" | "bedrock_converse")
        && !key.contains('/')
        && BEDROCK_VENDORS.iter().any(|v| key.starts_with(v))
    {
        Some(2)
    } else {
        None
    }
}

/// The table with an index of bare-name aliases, for matching recorded model names.
#[derive(Debug)]
pub struct PriceBook<'a> {
    table: &'a RateTable,
    /// Alias → table key, for names the table lists only with a prefix or suffix.
    aliases: HashMap<String, &'a str>,
}

/// A recorded model matched to a table entry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Match<'a> {
    /// The table key that priced it (`claude-sonnet-5-5`, `gemini/gemini-4-neon`).
    pub key: &'a str,
    /// Its rates.
    pub rates: &'a ModelRates,
}

impl<'a> PriceBook<'a> {
    /// Index `table`. A bare name (`gemini-4-neon` from `gemini/gemini-4-neon`,
    /// `claude-x` from Bedrock's `anthropic.claude-x-v1:0`) points at the best-ranked
    /// source; two equally ranked sources with different rates leave the name unpriced
    /// rather than guess.
    #[must_use]
    pub fn new(table: &'a RateTable) -> Self {
        let mut best: HashMap<String, (u8, Option<&'a str>)> = HashMap::new();
        for (key, entry) in &table.models {
            let Some(rank) = source_rank(key, &entry.provider) else {
                continue;
            };
            for alias in alias_names(key) {
                if alias == *key || table.models.contains_key(&alias) {
                    continue;
                }
                match best.get_mut(&alias) {
                    None => {
                        best.insert(alias, (rank, Some(key.as_str())));
                    }
                    Some(held) if rank < held.0 => *held = (rank, Some(key.as_str())),
                    Some(held) if rank == held.0 => {
                        if let Some(other) = held.1 {
                            if table.models.get(other).map(|m| m.rates) != Some(entry.rates) {
                                held.1 = None;
                            }
                        }
                    }
                    Some(_) => {}
                }
            }
        }
        let aliases = best
            .into_iter()
            .filter_map(|(alias, (_, key))| key.map(|k| (alias, k)))
            .collect();
        Self { table, aliases }
    }

    /// How many models the table lists.
    #[must_use]
    pub fn len(&self) -> usize {
        self.table.models.len()
    }

    /// True when the table lists no model.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.table.models.is_empty()
    }

    /// The table entry for a model name as an agent recorded it, or `None` (unpriced).
    /// Tried in order: the name as is (lowercased, a `[1m]` context marker dropped),
    /// without a router or provider prefix (`openrouter/…`, `models/…`), without a
    /// Bedrock region or vendor prefix, with Cursor's `claude-4.5-sonnet` order and
    /// dotted versions rewritten as `claude-sonnet-4-5`; then each of those without a
    /// date suffix (`-20250929`, `@20240620`), then without an effort or mode suffix
    /// (`-high`, `-thinking`). A name the table lists only with a date suffix takes
    /// the newest such date.
    #[must_use]
    pub fn resolve(&self, model: &str) -> Option<Match<'a>> {
        let name = normalize(model);
        let bare = after_slash(&name);
        if bare.is_empty() || SYNTHETIC.contains(&bare) || ALIASES.contains(&bare) {
            return None;
        }
        candidates(&name).iter().find_map(|c| self.find(c))
    }

    fn find(&self, name: &str) -> Option<Match<'a>> {
        if let Some((key, rates)) = self.table.models.get_key_value(name) {
            return Some(Match { key, rates });
        }
        if let Some(key) = self.aliases.get(name) {
            let (key, rates) = self.table.models.get_key_value(*key)?;
            return Some(Match { key, rates });
        }
        // Only a dated id is listed (`claude-3-5-haiku-20241022`): the newest date.
        let prefix = format!("{name}-");
        self.table
            .models
            .range(prefix.clone()..)
            .take_while(|(k, _)| k.starts_with(&prefix))
            .filter(|(k, _)| is_date(&k[prefix.len()..]))
            .last()
            .map(|(key, rates)| Match { key, rates })
    }
}

/// Lowercased and trimmed, with a bracketed variant (`claude-opus-4-6[1m]`) dropped.
fn normalize(model: &str) -> String {
    let name = model.trim().to_ascii_lowercase();
    match name.find('[') {
        Some(at) => name[..at].trim().to_owned(),
        None => name,
    }
}

/// The part after the last `/`.
fn after_slash(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// `20250929` or `2025-09-29`.
fn is_date(text: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match text.len() {
        8 => digits(text),
        10 => {
            let parts: Vec<&str> = text.split('-').collect();
            parts.len() == 3
                && parts[0].len() == 4
                && parts[1].len() == 2
                && parts[2].len() == 2
                && parts.iter().all(|p| digits(p))
        }
        _ => false,
    }
}

/// Bedrock's region and vendor prefixes and version suffix dropped:
/// `us.anthropic.claude-x-v1:0` → `claude-x`. The `-vN:M` suffix goes only when a
/// prefix did, so a plain name such as `deepseek-v3` keeps its version.
fn strip_bedrock(name: &str) -> String {
    let mut rest = name;
    for region in REGIONS {
        if let Some(r) = rest.strip_prefix(region) {
            rest = r;
            break;
        }
    }
    for vendor in BEDROCK_VENDORS {
        if let Some(r) = rest.strip_prefix(vendor) {
            rest = r;
            break;
        }
    }
    if rest.len() == name.len() {
        return rest.to_owned();
    }
    let rest = match rest.rfind("-v") {
        Some(at)
            if rest[at + 2..]
                .split(':')
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) =>
        {
            &rest[..at]
        }
        _ => rest,
    };
    rest.to_owned()
}

/// The names a table key may also be known by: without its provider path, without a
/// Bedrock vendor prefix and version, without a Vertex `@` version.
fn alias_names(key: &str) -> Vec<String> {
    let bare = after_slash(key);
    let mut out = vec![bare.to_owned()];
    let unbedrock = strip_bedrock(bare);
    out.push(unbedrock.clone());
    if let Some(at) = unbedrock.find('@') {
        out.push(unbedrock[..at].to_owned());
    }
    out.retain(|a| !a.is_empty());
    out.dedup();
    out
}

/// Without a trailing date (`-20250929`, `-2025-09-29`), a Vertex `@…` version, or
/// `-latest`.
fn strip_date(name: &str) -> String {
    if let Some(at) = name.find('@') {
        return name[..at].to_owned();
    }
    if let Some(rest) = name.strip_suffix("-latest") {
        return rest.to_owned();
    }
    for len in [8, 10] {
        if name.len() > len + 1 {
            let (head, tail) = name.split_at(name.len() - len);
            if is_date(tail) && head.ends_with('-') {
                return head[..head.len() - 1].to_owned();
            }
        }
    }
    name.to_owned()
}

/// Without trailing effort or mode suffixes (`-high`, `-thinking-high`).
fn strip_effort(name: &str) -> String {
    let mut name = name;
    for _ in 0..3 {
        match EFFORT_SUFFIXES
            .iter()
            .find_map(|s| name.strip_suffix(s).filter(|r| !r.is_empty()))
        {
            Some(rest) => name = rest,
            None => break,
        }
    }
    name.to_owned()
}

/// Claude names in Anthropic's API form: `claude-4.5-sonnet` (Cursor) →
/// `claude-sonnet-4-5`, `claude-sonnet-4.5` → `claude-sonnet-4-5`,
/// `claude-3.5-sonnet` → `claude-3-5-sonnet` (before 4 the version came first).
fn claude_canonical(name: &str) -> String {
    let Some(rest) = name.strip_prefix("claude-") else {
        return name.to_owned();
    };
    let parts: Vec<&str> = rest.split('-').collect();
    let is_version = |p: &str| {
        !p.is_empty()
            && p.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && p.as_bytes()[0].is_ascii_digit()
    };
    let is_family = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_lowercase());
    if parts.len() >= 2 && is_version(parts[0]) && is_family(parts[1]) {
        let version = parts[0].replace('.', "-");
        let major: u32 = parts[0]
            .split('.')
            .next()
            .and_then(|m| m.parse().ok())
            .unwrap_or(0);
        let tail = parts[2..].iter().fold(String::new(), |mut acc, p| {
            acc.push('-');
            acc.push_str(p);
            acc
        });
        return if major >= 4 {
            format!("claude-{}-{version}{tail}", parts[1])
        } else {
            format!("claude-{version}-{}{tail}", parts[1])
        };
    }
    name.replace('.', "-")
}

/// Every form of a recorded name to look up, most specific first, without repeats.
fn candidates(name: &str) -> Vec<String> {
    let bare = after_slash(name);
    let mut firsts: Vec<String> = Vec::new();
    for base in [name.to_owned(), bare.to_owned(), strip_bedrock(bare)] {
        let canonical = claude_canonical(&base);
        firsts.push(base);
        firsts.push(canonical);
    }
    let mut all = firsts.clone();
    all.extend(firsts.iter().map(|c| strip_date(c)));
    all.extend(firsts.iter().map(|c| strip_effort(c)));
    all.extend(firsts.iter().map(|c| strip_date(&strip_effort(c))));
    all.extend(firsts.iter().map(|c| strip_effort(&strip_date(c))));
    let mut seen = HashSet::new();
    all.retain(|c| !c.is_empty() && seen.insert(c.clone()));
    all
}

/// Estimated US dollars per token kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Cost {
    /// Uncached input.
    pub input: f64,
    /// Output, reasoning included.
    pub output: f64,
    /// Cache reads.
    pub cache_read: f64,
    /// Cache writes.
    pub cache_write: f64,
}

impl Cost {
    /// The sum of every kind.
    #[must_use]
    pub fn total(&self) -> f64 {
        self.input + self.output + self.cache_read + self.cache_write
    }

    /// Add `other` kind by kind.
    pub fn add(&mut self, other: &Self) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
    }
}

#[allow(clippy::cast_precision_loss)] // token counts stay far below 2^52
fn float(tokens: u64) -> f64 {
    tokens as f64
}

/// `tokens` at `rates` (see the module notes for the fallbacks).
#[must_use]
pub fn cost_of(tokens: &TokenTotals, rates: &Rates) -> Cost {
    Cost {
        input: float(tokens.input) * rates.input,
        output: float(tokens.output) * rates.output,
        cache_read: float(tokens.cache_read) * rates.cache_read_rate(),
        cache_write: float(tokens.cache_write) * rates.cache_write_rate(),
    }
}

/// What the cache reads in `tokens` would have cost more as uncached input, at
/// `rates`; never negative.
#[must_use]
pub fn cache_savings(tokens: &TokenTotals, rates: &Rates) -> f64 {
    float(tokens.cache_read) * (rates.input - rates.cache_read_rate()).max(0.0)
}

/// Estimated cost of a period, broken down by agent, model, and day. Never stored.
#[derive(Debug, Clone, Serialize)]
pub struct PriceReport {
    /// First local day covered (`YYYY-MM-DD`); none when nothing is covered.
    pub from: Option<String>,
    /// Today, local (`YYYY-MM-DD`).
    pub to: String,
    /// The estimate for every priced token, per kind.
    pub cost: Cost,
    /// Cache-read tokens × (input rate − cache-read rate), vs. uncached list price.
    pub cache_savings: f64,
    /// Tokens of models the table priced.
    pub priced_tokens: TokenTotals,
    /// Tokens of models it did not (unknown or unrecorded): left out of every cost.
    pub unpriced_tokens: TokenTotals,
    /// One entry per local day, oldest first: every day of the period when `days` is
    /// set, otherwise only days with use.
    pub days: Vec<DayCost>,
    /// Per agent (Gemini CLI and Antigravity as one), largest estimate first.
    pub agents: Vec<AgentCost>,
    /// Per recorded model name, largest estimate first, unpriced ones last.
    pub models: Vec<ModelCost>,
}

/// One local day's estimate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DayCost {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// The estimate for that day's priced tokens.
    pub cost: f64,
    /// That day's priced tokens.
    pub priced_tokens: u64,
    /// That day's unpriced tokens.
    pub unpriced_tokens: u64,
}

/// One agent's estimate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentCost {
    /// Which agent ([`usage_agent`]).
    pub agent: Agent,
    /// Its label ([`usage_label`]).
    pub label: String,
    /// The estimate for its priced tokens.
    pub cost: Cost,
    /// Its cache savings.
    pub cache_savings: f64,
    /// Its priced tokens.
    pub priced_tokens: TokenTotals,
    /// Its unpriced tokens.
    pub unpriced_tokens: TokenTotals,
}

/// One recorded model's estimate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelCost {
    /// The name as recorded; empty when no model was recorded.
    pub model: String,
    /// The table entry that priced it; `None` when unpriced.
    pub rate_key: Option<String>,
    /// Its rates; `None` when unpriced.
    pub rates: Option<Rates>,
    /// Its tokens.
    pub tokens: TokenTotals,
    /// The estimate; `None` when unpriced (never 0 for an unknown model).
    pub cost: Option<Cost>,
    /// Its cache savings; 0 when unpriced.
    pub cache_savings: f64,
    /// The agents that used it, in [`vendor_order`].
    pub agents: Vec<Agent>,
}

#[derive(Default)]
struct AgentAcc {
    cost: Cost,
    savings: f64,
    priced: TokenTotals,
    unpriced: TokenTotals,
}

#[derive(Default)]
struct DayAcc {
    cost: f64,
    priced: u64,
    unpriced: u64,
}

struct ModelAcc<'a> {
    hit: Option<Match<'a>>,
    tokens: TokenTotals,
    cost: Cost,
    savings: f64,
    agents: HashSet<Agent>,
}

/// Estimated cost of `sessions` in the user's time zone, up to now, for the same
/// selection as [`crate::usage`].
#[must_use]
pub fn price_usage(sessions: &[Session], options: &UsageOptions, book: &PriceBook) -> PriceReport {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    price_usage_in(sessions, options, book, now_ms, &Local)
}

/// [`price_usage`] for a given time zone and "now"; pure, for tests.
#[must_use]
pub fn price_usage_in<Tz: TimeZone>(
    sessions: &[Session],
    options: &UsageOptions,
    book: &PriceBook,
    now_ms: u64,
    tz: &Tz,
) -> PriceReport {
    let today = local_date(tz, now_ms).unwrap_or_default();
    let first_day = match options.days {
        0 => None,
        n => today.checked_sub_days(Days::new(u64::from(n - 1))),
    };
    let mut cost = Cost::default();
    let mut savings = 0.0;
    let mut priced = TokenTotals::default();
    let mut unpriced = TokenTotals::default();
    let mut days: BTreeMap<NaiveDate, DayAcc> = BTreeMap::new();
    let mut agents: HashMap<Agent, AgentAcc> = HashMap::new();
    let mut models: HashMap<String, ModelAcc> = HashMap::new();

    for s in sessions {
        if !selected(s, options) {
            continue;
        }
        let group = usage_agent(&s.agent);
        for slot in &s.usage {
            let Some(date) = local_date(tz, slot.start_ms) else {
                continue;
            };
            if first_day.is_some_and(|first| date < first) || date > today {
                continue;
            }
            let name = slot.model.clone().unwrap_or_default();
            let model = models.entry(name).or_insert_with_key(|name| ModelAcc {
                hit: if name.is_empty() {
                    None
                } else {
                    book.resolve(name)
                },
                tokens: TokenTotals::default(),
                cost: Cost::default(),
                savings: 0.0,
                agents: HashSet::new(),
            });
            model.tokens.add(&slot.tokens);
            model.agents.insert(group.clone());
            let agent = agents.entry(group.clone()).or_default();
            let day = days.entry(date).or_default();
            if let Some(hit) = model.hit {
                let c = cost_of(&slot.tokens, &hit.rates.rates);
                let s = cache_savings(&slot.tokens, &hit.rates.rates);
                cost.add(&c);
                savings += s;
                priced.add(&slot.tokens);
                model.cost.add(&c);
                model.savings += s;
                agent.cost.add(&c);
                agent.savings += s;
                agent.priced.add(&slot.tokens);
                day.cost += c.total();
                day.priced = day.priced.saturating_add(slot.tokens.total());
            } else {
                unpriced.add(&slot.tokens);
                agent.unpriced.add(&slot.tokens);
                day.unpriced = day.unpriced.saturating_add(slot.tokens.total());
            }
        }
    }

    if let Some(mut date) = first_day {
        while date <= today {
            days.entry(date).or_default();
            match date.succ_opt() {
                Some(next) => date = next,
                None => break,
            }
        }
    }
    let from = first_day.or_else(|| days.keys().next().copied());
    PriceReport {
        from: from.map(|d| d.to_string()),
        to: today.to_string(),
        cost,
        cache_savings: savings,
        priced_tokens: priced,
        unpriced_tokens: unpriced,
        days: days
            .into_iter()
            .map(|(date, acc)| DayCost {
                date: date.to_string(),
                cost: acc.cost,
                priced_tokens: acc.priced,
                unpriced_tokens: acc.unpriced,
            })
            .collect(),
        agents: agent_list(agents),
        models: model_list(models),
    }
}

fn agent_list(agents: HashMap<Agent, AgentAcc>) -> Vec<AgentCost> {
    let mut out: Vec<AgentCost> = agents
        .into_iter()
        .filter(|(_, a)| a.priced.total() > 0 || a.unpriced.total() > 0)
        .map(|(agent, a)| AgentCost {
            label: usage_label(&agent),
            agent,
            cost: a.cost,
            cache_savings: a.savings,
            priced_tokens: a.priced,
            unpriced_tokens: a.unpriced,
        })
        .collect();
    out.sort_by(|a, b| {
        b.cost
            .total()
            .total_cmp(&a.cost.total())
            .then_with(|| vendor_order(&a.agent, &b.agent))
    });
    out
}

fn model_list(models: HashMap<String, ModelAcc>) -> Vec<ModelCost> {
    let mut out: Vec<ModelCost> = models
        .into_iter()
        .filter(|(_, m)| m.tokens.total() > 0)
        .map(|(model, m)| {
            let mut agents: Vec<Agent> = m.agents.into_iter().collect();
            agents.sort_by(vendor_order);
            ModelCost {
                model,
                rate_key: m.hit.map(|h| h.key.to_owned()),
                rates: m.hit.map(|h| h.rates.rates),
                tokens: m.tokens,
                cost: m.hit.map(|_| m.cost),
                cache_savings: m.savings,
                agents,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        let cost = |m: &ModelCost| m.cost.map_or(-1.0, |c| c.total());
        cost(b)
            .total_cmp(&cost(a))
            .then_with(|| b.tokens.total().cmp(&a.tokens.total()))
            .then_with(|| a.model.cmp(&b.model))
    });
    out
}

/// Download LiteLLM's table, trim it, and store it under `data_dir`, replacing the
/// last one only when the new one parsed. Call it only when the user turned prices on.
///
/// # Errors
///
/// A sentence for the view: no `curl`, no network, a timeout, GitHub's refusal or rate
/// limit, a download that is not a price list, or a file that could not be saved. The
/// last stored table is kept in every case.
pub fn update_rates(data_dir: &Path, now_ms: u64) -> Result<RateTable, String> {
    update_with(&Curl, data_dir, now_ms)
}

fn update_with(http: &dyn Http, data_dir: &Path, now_ms: u64) -> Result<RateTable, String> {
    let request = Request {
        url: SOURCE_URL,
        headers: vec![
            ("Accept", "application/json".to_owned()),
            ("User-Agent", "Yardmaster".to_owned()),
        ],
        timeout: TIMEOUT,
    };
    let response = http
        .get_document(&request, MAX_DOWNLOAD)
        .map_err(|e| format!("Could not download the price list ({e})."))?;
    match response.status {
        200 => {}
        403 | 429 => {
            let wait = response
                .retry_after_secs
                .map(|s| format!(" Try again in {} min.", s.div_ceil(60).clamp(1, 1440)))
                .unwrap_or_default();
            return Err(format!(
                "GitHub is limiting downloads right now ({}); the last price list is kept.{wait}",
                response.status
            ));
        }
        other => {
            return Err(format!(
                "GitHub answered {other}; the last price list is kept."
            ))
        }
    }
    let table = RateTable::from_litellm(&response.body, now_ms)?;
    table
        .save(data_dir)
        .map_err(|e| format!("Could not save the price list ({e})."))?;
    Ok(table)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use chrono::FixedOffset;

    use super::*;
    use crate::claude_limits::http::Response;
    use crate::model::UsageSlot;

    /// Hand-written, in the shape of LiteLLM's table; the numbers are made up.
    const LITELLM: &str = r#"{
        "sample_spec": {"input_cost_per_token": 0, "output_cost_per_token": 0, "litellm_provider": "one of …", "mode": "one of: chat, embedding"},
        "claude-sonnet-9-9": {"litellm_provider": "anthropic", "mode": "chat",
            "input_cost_per_token": 3e-06, "output_cost_per_token": 1.5e-05,
            "cache_read_input_token_cost": 3e-07, "cache_creation_input_token_cost": 3.75e-06,
            "cache_creation_input_token_cost_above_1hr": 6e-06,
            "input_cost_per_token_batches": 1.5e-06,
            "input_cost_per_token_above_200k_tokens": 6e-06, "output_cost_per_token_above_200k_tokens": 2.25e-05,
            "cache_read_input_token_cost_above_200k_tokens": 6e-07,
            "input_cost_per_token_above_200k_tokens_priority": 1e-05},
        "claude-haiku-9-1-20260101": {"litellm_provider": "anthropic", "mode": "chat", "input_cost_per_token": 1e-06, "output_cost_per_token": 5e-06},
        "claude-haiku-9-1-20260301": {"litellm_provider": "anthropic", "mode": "chat", "input_cost_per_token": 2e-06, "output_cost_per_token": 6e-06},
        "gemini/gemini-9-neon": {"litellm_provider": "gemini", "mode": "chat", "input_cost_per_token": 2e-06, "output_cost_per_token": 1.2e-05, "cache_read_input_token_cost": 2e-07},
        "vertex_ai/gemini-9-neon": {"litellm_provider": "vertex_ai-language-models", "mode": "chat", "input_cost_per_token": 2.5e-06, "output_cost_per_token": 1.2e-05},
        "vertex_ai/claude-fable-9-1@default": {"litellm_provider": "vertex_ai-anthropic_models", "mode": "chat", "input_cost_per_token": 8e-06, "output_cost_per_token": 4e-05},
        "anthropic.claude-mythos-9-v1:0": {"litellm_provider": "bedrock_converse", "mode": "chat", "input_cost_per_token": 9e-06, "output_cost_per_token": 4.5e-05},
        "us.anthropic.claude-mythos-9-v1:0": {"litellm_provider": "bedrock_converse", "mode": "chat", "input_cost_per_token": 9.9e-06, "output_cost_per_token": 4.95e-05},
        "openrouter/openai/gpt-9-sol": {"litellm_provider": "openrouter", "mode": "chat", "input_cost_per_token": 1e-04, "output_cost_per_token": 1e-04},
        "gpt-9-sol": {"litellm_provider": "openai", "mode": "responses", "input_cost_per_token": 2e-06, "output_cost_per_token": 1e-05, "cache_read_input_token_cost": 2e-07},
        "text-embedding-9": {"litellm_provider": "openai", "mode": "embedding", "input_cost_per_token": 1e-07, "output_cost_per_token": 0},
        "gpt-9-no-output": {"litellm_provider": "openai", "mode": "chat", "input_cost_per_token": 1e-06},
        "gpt-9-negative": {"litellm_provider": "openai", "mode": "chat", "input_cost_per_token": -1, "output_cost_per_token": 1e-06},
        "mistral/twin-a": {"litellm_provider": "mistral", "mode": "chat", "input_cost_per_token": 1e-06, "output_cost_per_token": 1e-06},
        "codestral/twin-a": {"litellm_provider": "codestral", "mode": "chat", "input_cost_per_token": 2e-06, "output_cost_per_token": 2e-06},
        "deepseek-flash": {"litellm_provider": "deepseek", "mode": "chat", "input_cost_per_token": 3e-07, "output_cost_per_token": 1.2e-06, "cache_read_input_token_cost": 6e-09, "cache_creation_input_token_cost": 0.0}
    }"#;

    fn table() -> RateTable {
        RateTable::from_litellm(LITELLM.as_bytes(), 1_000).unwrap()
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
    }

    fn tokens(input: u64, output: u64, cache_read: u64, cache_write: u64) -> TokenTotals {
        TokenTotals {
            input,
            output,
            cache_read,
            cache_write,
            reasoning: 0,
        }
    }

    #[test]
    fn the_trimmed_table_keeps_first_party_clouds_and_rate_fields_only() {
        let t = table();
        let keys: Vec<&str> = t.models.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            vec![
                "anthropic.claude-mythos-9-v1:0",
                "claude-haiku-9-1-20260101",
                "claude-haiku-9-1-20260301",
                "claude-sonnet-9-9",
                "codestral/twin-a",
                "deepseek-flash",
                "gemini/gemini-9-neon",
                "gpt-9-sol",
                "mistral/twin-a",
                "vertex_ai/claude-fable-9-1@default",
                "vertex_ai/gemini-9-neon",
            ]
        );
        let sonnet = &t.models["claude-sonnet-9-9"];
        assert_eq!(sonnet.provider, "anthropic");
        assert_eq!(sonnet.rates.cache_read, Some(3e-07));
        assert_eq!(sonnet.rates.cache_write_5m, Some(3.75e-06));
        assert_eq!(sonnet.rates.cache_write_1h, Some(6e-06));
        assert_eq!(sonnet.tiers.len(), 1);
        assert_eq!(sonnet.tiers[0].above_tokens, 200_000);
        assert!((sonnet.tiers[0].rates.input - 6e-06).abs() < 1e-18);
        assert_eq!(sonnet.tiers[0].rates.cache_read, Some(6e-07));
        assert_eq!(t.source, SOURCE_URL);
        assert_eq!(t.fetched_ms, 1_000);
        // Only the rate fields survive: no batch, priority, or capability keys.
        let json = serde_json::to_string(&t).unwrap();
        assert!(
            !json.contains("batches") && !json.contains("priority"),
            "{json}"
        );
    }

    #[test]
    fn unpriced_names_carry_a_reason() {
        assert_eq!(unpriced_reason(""), Unpriced::NoModel);
        assert_eq!(unpriced_reason("  "), Unpriced::NoModel);
        assert_eq!(unpriced_reason("<synthetic>"), Unpriced::NotAModel);
        assert_eq!(unpriced_reason("Sonnet"), Unpriced::Alias);
        assert_eq!(unpriced_reason("cursor/auto"), Unpriced::Alias);
        assert_eq!(unpriced_reason("glm-9-air"), Unpriced::NotListed);
        assert_eq!(
            serde_json::to_string(&Unpriced::NotAModel).unwrap(),
            "\"not-a-model\""
        );
    }

    #[test]
    fn a_download_that_is_not_a_table_is_refused() {
        assert!(RateTable::from_litellm(b"<html>", 1).is_err());
        assert!(RateTable::from_litellm(b"[1,2]", 1).is_err());
        assert!(RateTable::from_litellm(br#"{"x": {"litellm_provider": "openrouter", "input_cost_per_token": 1, "output_cost_per_token": 1}}"#, 1).is_err());
    }

    #[test]
    fn recorded_names_match_table_keys() {
        let t = table();
        let book = PriceBook::new(&t);
        let key = |m: &str| book.resolve(m).map(|h| h.key);
        assert_eq!(key("claude-sonnet-9-9"), Some("claude-sonnet-9-9"));
        assert_eq!(key("Claude-Sonnet-9-9[1m]"), Some("claude-sonnet-9-9"));
        assert_eq!(key("claude-sonnet-9-9-20260101"), Some("claude-sonnet-9-9"));
        assert_eq!(
            key("anthropic/claude-sonnet-9-9"),
            Some("claude-sonnet-9-9")
        );
        assert_eq!(
            key("us.anthropic.claude-sonnet-9-9-v1:0"),
            Some("claude-sonnet-9-9")
        );
        // Cursor's order and dotted versions.
        assert_eq!(key("claude-9.9-sonnet-thinking"), Some("claude-sonnet-9-9"));
        assert_eq!(key("claude-sonnet-9.9"), Some("claude-sonnet-9-9"));
        // Only dated ids listed: the newest date.
        assert_eq!(key("claude-haiku-9-1"), Some("claude-haiku-9-1-20260301"));
        // A provider prefix in the table: the maker's own API beats Vertex.
        assert_eq!(key("gemini-9-neon"), Some("gemini/gemini-9-neon"));
        assert_eq!(key("models/gemini-9-neon"), Some("gemini/gemini-9-neon"));
        assert_eq!(key("gemini-9-neon-xhigh"), Some("gemini/gemini-9-neon"));
        assert_eq!(key("gemini-9-neon-high"), Some("gemini/gemini-9-neon"));
        assert_eq!(
            key("claude-fable-9-1"),
            Some("vertex_ai/claude-fable-9-1@default")
        );
        assert_eq!(
            key("claude-mythos-9"),
            Some("anthropic.claude-mythos-9-v1:0")
        );
        // A reseller's price never stands in for the list price.
        assert_eq!(key("openrouter/openai/gpt-9-sol"), Some("gpt-9-sol"));
        assert_eq!(key("gpt-9-sol"), Some("gpt-9-sol"));
        assert_eq!(key("deepseek-flash"), Some("deepseek-flash"));
        // Two first-party sources disagree on a bare name: unpriced, not a guess.
        assert_eq!(key("twin-a"), None);
        assert_eq!(key("mistral/twin-a"), Some("mistral/twin-a"));
        // Unknown and non-model names stay unpriced.
        for name in [
            "grok-bot-default",
            "<synthetic>",
            "opus",
            "sonnet[1m]",
            "",
            "auto",
            "text-embedding-9",
        ] {
            assert_eq!(key(name), None, "{name}");
        }
    }

    #[test]
    fn name_helpers() {
        assert_eq!(strip_date("claude-x-20250929"), "claude-x");
        assert_eq!(strip_date("gpt-x-2025-08-07"), "gpt-x");
        assert_eq!(strip_date("claude-x@20240620"), "claude-x");
        assert_eq!(strip_date("deepseek-flash-latest"), "deepseek-flash");
        assert_eq!(strip_date("gpt-4"), "gpt-4");
        assert_eq!(strip_effort("gpt-x-thinking-high"), "gpt-x");
        assert_eq!(strip_effort("-high"), "-high");
        assert_eq!(claude_canonical("claude-3.5-sonnet"), "claude-3-5-sonnet");
        assert_eq!(claude_canonical("claude-4-opus"), "claude-opus-4");
        assert_eq!(claude_canonical("claude-opus-4-1"), "claude-opus-4-1");
        assert_eq!(strip_bedrock("eu.anthropic.claude-x-v2:0"), "claude-x");
        assert_eq!(strip_bedrock("claude-vintage"), "claude-vintage");
        // A version suffix goes only with a Bedrock prefix: no bare `deepseek` alias.
        assert_eq!(strip_bedrock("deepseek-v3"), "deepseek-v3");
        assert_eq!(strip_bedrock("deepseek.deepseek-v3-v1:0"), "deepseek-v3");
        assert!(!alias_names("deepseek-v3").contains(&"deepseek".to_owned()));
    }

    #[test]
    fn costs_use_each_rate_and_fall_back_to_input() {
        let full = Rates {
            input: 3e-06,
            output: 1.5e-05,
            cache_read: Some(3e-07),
            cache_write_5m: Some(3.75e-06),
            cache_write_1h: Some(6e-06),
        };
        let t = tokens(1_000_000, 100_000, 10_000_000, 1_000_000);
        let c = cost_of(&t, &full);
        assert!(close(c.input, 3.0));
        assert!(close(c.output, 1.5));
        assert!(close(c.cache_read, 3.0));
        assert!(close(c.cache_write, 3.75));
        assert!(close(c.total(), 11.25));
        assert!(close(cache_savings(&t, &full), 27.0));
        // No cache rates: cache tokens cost what uncached input costs, and save nothing.
        let bare = Rates {
            input: 1e-06,
            output: 2e-06,
            ..Rates::default()
        };
        let c = cost_of(&t, &bare);
        assert!(close(c.cache_read, 10.0));
        assert!(close(c.cache_write, 1.0));
        assert!(close(cache_savings(&t, &bare), 0.0));
        // Reasoning is inside output and is not charged again.
        let mut r = tokens(0, 100, 0, 0);
        r.reasoning = 60;
        assert!(close(cost_of(&r, &bare).total(), 100.0 * 2e-06));
    }

    const DAY: u64 = 86_400_000;
    /// 2026-10-03T00:00:00Z.
    const OCT_3: u64 = 1_790_985_600_000;

    fn session(agent: Agent, id: &str, slots: Vec<(u64, Option<&str>, TokenTotals)>) -> Session {
        let mut s = Session::new(agent, id.to_owned(), PathBuf::from(format!("/x/{id}")));
        s.usage = slots
            .into_iter()
            .map(|(start_ms, model, tokens)| UsageSlot {
                start_ms,
                model: model.map(str::to_owned),
                tokens,
            })
            .collect();
        s
    }

    #[test]
    fn a_report_prices_known_models_and_leaves_the_rest_unpriced() {
        let t = table();
        let book = PriceBook::new(&t);
        let utc = FixedOffset::east_opt(0).unwrap();
        let sessions = vec![
            session(
                Agent::ClaudeCode,
                "a",
                vec![
                    (
                        OCT_3 + 3_600_000,
                        Some("claude-sonnet-9-9"),
                        tokens(1_000_000, 0, 0, 0),
                    ),
                    (
                        OCT_3 - DAY,
                        Some("claude-sonnet-9-9"),
                        tokens(0, 1_000_000, 0, 0),
                    ),
                    // Outside a 3-day period.
                    (
                        OCT_3 - 5 * DAY,
                        Some("claude-sonnet-9-9"),
                        tokens(9_000_000, 0, 0, 0),
                    ),
                ],
            ),
            session(
                Agent::Antigravity,
                "b",
                vec![
                    (
                        OCT_3,
                        Some("gemini-9-neon-high"),
                        tokens(0, 0, 1_000_000, 0),
                    ),
                    (OCT_3, Some("grok-bot-default"), tokens(500, 500, 0, 0)),
                    (OCT_3, None, tokens(7, 0, 0, 0)),
                ],
            ),
        ];
        let options = UsageOptions {
            days: 3,
            ..UsageOptions::default()
        };
        let r = price_usage_in(&sessions, &options, &book, OCT_3 + 7_200_000, &utc);
        assert_eq!(r.from.as_deref(), Some("2026-10-01"));
        assert_eq!(r.to, "2026-10-03");
        // 3.0 input + 15.0 output + 0.2 cache read.
        assert!(close(r.cost.total(), 18.2), "{}", r.cost.total());
        assert!(close(r.cache_savings, 1.8));
        assert_eq!(r.unpriced_tokens.total(), 1_007);
        assert_eq!(r.priced_tokens.total(), 3_000_000);
        let dates: Vec<&str> = r.days.iter().map(|d| d.date.as_str()).collect();
        assert_eq!(dates, vec!["2026-10-01", "2026-10-02", "2026-10-03"]);
        assert!(close(r.days[1].cost, 15.0));
        assert!(close(r.days[2].cost, 3.2));
        assert_eq!(r.days[2].unpriced_tokens, 1_007);
        assert!(close(
            r.days.iter().map(|d| d.cost).sum::<f64>(),
            r.cost.total()
        ));

        assert_eq!(r.agents.len(), 2);
        assert_eq!(r.agents[0].agent, Agent::ClaudeCode);
        assert!(close(r.agents[0].cost.total(), 18.0));
        // Antigravity counts under Gemini, as in Usage.
        assert_eq!(r.agents[1].agent, Agent::GeminiCli);
        assert_eq!(r.agents[1].label, "Gemini");
        assert_eq!(r.agents[1].unpriced_tokens.total(), 1_007);

        let models: Vec<(&str, Option<&str>)> = r
            .models
            .iter()
            .map(|m| (m.model.as_str(), m.rate_key.as_deref()))
            .collect();
        assert_eq!(
            models,
            vec![
                ("claude-sonnet-9-9", Some("claude-sonnet-9-9")),
                ("gemini-9-neon-high", Some("gemini/gemini-9-neon")),
                ("grok-bot-default", None),
                ("", None),
            ]
        );
        let unknown = &r.models[2];
        assert_eq!(unknown.cost, None, "an unknown model is unpriced, never $0");
        assert_eq!(unknown.rates, None);
        assert_eq!(unknown.agents, vec![Agent::GeminiCli]);
        assert!(close(
            r.models
                .iter()
                .filter_map(|m| m.cost)
                .map(|c| c.total())
                .sum::<f64>(),
            r.cost.total()
        ));

        // An agent filter narrows every number.
        let only = UsageOptions {
            days: 3,
            agent: Some(Agent::GeminiCli),
            ..UsageOptions::default()
        };
        let g = price_usage_in(&sessions, &only, &book, OCT_3 + 7_200_000, &utc);
        assert!(close(g.cost.total(), 0.2));
        assert_eq!(g.agents.len(), 1);
    }

    /// Each request a fake saw: URL, headers, body cap.
    type Seen = Vec<(String, Vec<(&'static str, String)>, u64)>;

    struct FakeHttp {
        answer: Result<Response, String>,
        seen: RefCell<Seen>,
    }

    impl FakeHttp {
        fn new(answer: Result<Response, String>) -> Self {
            Self {
                answer,
                seen: RefCell::new(Vec::new()),
            }
        }
    }

    impl Http for FakeHttp {
        fn get(&self, _request: &Request<'_>) -> Result<Response, String> {
            Err("prices use get_document".to_owned())
        }

        fn get_document(&self, request: &Request<'_>, max_body: u64) -> Result<Response, String> {
            self.seen.borrow_mut().push((
                request.url.to_owned(),
                request.headers.clone(),
                max_body,
            ));
            self.answer.clone()
        }
    }

    fn answer(status: u16, body: &str) -> Response {
        Response {
            status,
            retry_after_secs: None,
            cf_mitigated: false,
            body: body.as_bytes().to_vec(),
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("yardmaster-pricing-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn one_plain_get_of_the_public_table_is_stored_trimmed() {
        let dir = temp_dir("fetch");
        let http = FakeHttp::new(Ok(answer(200, LITELLM)));
        let t = update_with(&http, &dir, 42).unwrap();
        let seen = http.seen.borrow();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, SOURCE_URL);
        let names: Vec<&str> = seen[0].1.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, vec!["Accept", "User-Agent"], "no credential is sent");
        assert_eq!(seen[0].2, MAX_DOWNLOAD);
        let stored = RateTable::load(&dir).unwrap();
        assert_eq!(stored, t);
        assert_eq!(stored.fetched_ms, 42);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(RateTable::path(&dir))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_fetch_keeps_the_last_table() {
        let dir = temp_dir("keep");
        update_with(&FakeHttp::new(Ok(answer(200, LITELLM))), &dir, 1).unwrap();
        let before = std::fs::read(RateTable::path(&dir)).unwrap();
        let mut limited = answer(429, "");
        limited.retry_after_secs = Some(90);
        let e = update_with(&FakeHttp::new(Ok(limited)), &dir, 2).unwrap_err();
        assert!(
            e.contains("429") && e.contains("kept") && e.contains("2 min"),
            "{e}"
        );
        let e = update_with(&FakeHttp::new(Ok(answer(403, ""))), &dir, 2).unwrap_err();
        assert!(e.contains("403"), "{e}");
        let e = update_with(&FakeHttp::new(Ok(answer(500, ""))), &dir, 2).unwrap_err();
        assert!(e.contains("500"), "{e}");
        let e = update_with(&FakeHttp::new(Ok(answer(200, "<html>"))), &dir, 2).unwrap_err();
        assert!(e.contains("not a price list"), "{e}");
        let e = update_with(
            &FakeHttp::new(Err("curl is not installed".to_owned())),
            &dir,
            2,
        )
        .unwrap_err();
        assert!(e.contains("curl is not installed"), "{e}");
        assert_eq!(std::fs::read(RateTable::path(&dir)).unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_file_is_set_aside_never_deleted() {
        let dir = temp_dir("bad");
        assert_eq!(RateTable::load(&dir), None);
        let path = RateTable::path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"{ not json").unwrap();
        assert_eq!(RateTable::load(&dir), None);
        assert!(!path.exists());
        let aside = path.with_file_name("rates.json.bad");
        assert_eq!(std::fs::read(&aside).unwrap(), b"{ not json");
        std::fs::write(&path, b"also broken").unwrap();
        assert_eq!(RateTable::load(&dir), None);
        assert_eq!(
            std::fs::read(path.with_file_name("rates.json.bad.1")).unwrap(),
            b"also broken"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
