// Fixture for the Prices page in `pnpm dev`: invented hourly use per agent and model,
// priced with invented list rates and summed the way `pricing_view.rs` sums the real
// ledger (hidden agents only in their own row, unpriced models never $0, the period
// before at the same step). Dev only; nothing here is bundled into production builds.

import type {
  KnownAgentId,
  PriceAgent,
  PriceBucket,
  PriceChartModel,
  PricePageRequest,
  PriceSplit,
  PriceStatus,
  PriceView,
  UnpricedModel,
  UnpricedReason,
} from "../types";

const HOUR = 3_600_000;

/** USD per million tokens: input, output, cache read, cache write. */
type Rates = [number, number, number, number];

interface ModelDef {
  /** As the agent recorded it. */
  name: string;
  /** The rate-table key it resolves to; null when it has no list price. */
  key: string | null;
  rates: Rates | null;
  reason?: UnpricedReason;
  share: number;
}

interface AgentDef {
  agent: KnownAgentId;
  label: string;
  /** Tokens in a busy hour. */
  peak: number;
  models: ModelDef[];
}

const OPUS: Rates = [5, 25, 0.5, 6.25];
const SONNET: Rates = [3, 15, 0.3, 3.75];

const AGENTS: readonly AgentDef[] = [
  {
    agent: "claude-code",
    label: "Claude Code",
    peak: 4_200_000,
    models: [
      { name: "claude-opus-5-5", key: "claude-opus-5-5", rates: OPUS, share: 0.6 },
      { name: "claude-sonnet-5-5", key: "claude-sonnet-5-5", rates: SONNET, share: 0.33 },
      { name: "claude-haiku-5-5", key: "claude-haiku-5-5", rates: [1, 5, 0.1, 1.25], share: 0.05 },
      { name: "opus", key: null, rates: null, reason: "alias", share: 0.015 },
      { name: "<synthetic>", key: null, rates: null, reason: "not-a-model", share: 0.005 },
    ],
  },
  {
    agent: "codex",
    label: "Codex",
    peak: 1_600_000,
    models: [
      { name: "gpt-5.5-codex", key: "gpt-5.5-codex", rates: [1.25, 10, 0.125, 1.25], share: 0.8 },
      { name: "gpt-5.5", key: "gpt-5.5", rates: [1.25, 10, 0.125, 1.25], share: 0.2 },
    ],
  },
  {
    agent: "cursor",
    label: "Cursor",
    peak: 500_000,
    models: [
      { name: "composer-2", key: null, rates: null, reason: "not-listed", share: 0.6 },
      { name: "claude-sonnet-5-5", key: "claude-sonnet-5-5", rates: SONNET, share: 0.4 },
    ],
  },
  {
    agent: "gemini-cli",
    label: "Gemini CLI",
    peak: 900_000,
    models: [
      { name: "gemini-3-pro-preview", key: "gemini/gemini-3-pro-preview", rates: [2, 12, 0.2, 2], share: 0.7 },
      { name: "gemini-3-flash", key: "gemini/gemini-3-flash", rates: [0.3, 2.5, 0.03, 0.3], share: 0.25 },
      { name: "", key: null, rates: null, reason: "no-model", share: 0.05 },
    ],
  },
  {
    agent: "opencode",
    label: "OpenCode",
    peak: 700_000,
    models: [
      { name: "deepseek-v4", key: "deepseek/deepseek-v4", rates: [0.27, 1.1, 0.07, 0.27], share: 0.5 },
      { name: "kimi-k3", key: "moonshot/kimi-k3", rates: [0.6, 2.5, 0.15, 0.6], share: 0.2 },
      { name: "grok-bot-default", key: null, rates: null, reason: "not-listed", share: 0.3 },
    ],
  },
];

/** Token mix of an hour: input, output, cache read, cache write. */
const MIX = [0.03, 0.015, 0.87, 0.085] as const;

/** Quiet nights, busy late mornings and afternoons. */
const HOUR_SHAPE = [
  0.02, 0.01, 0.01, 0.01, 0.01, 0.02, 0.05, 0.15, 0.35, 0.8, 1, 0.95, 0.5, 0.7, 0.9, 1, 0.9, 0.75, 0.45, 0.3, 0.35, 0.3, 0.12, 0.05,
];

/** A stable 0–1 value per (hour, salt), so the fixture is the same on every load. */
function noise(n: number, salt: number): number {
  let t = (Math.imul(n, 0x9e3779b1) ^ Math.imul(salt + 1, 0x85ebca6b)) >>> 0;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
}

interface Slot {
  agent: number;
  model: ModelDef;
  tokens: number;
  cost: PriceSplit;
  savings: number;
}

/** What each agent and model used in one local hour. */
function hourSlots(startMs: number): Slot[] {
  const at = new Date(startMs);
  const hourIndex = Math.floor(startMs / HOUR);
  const day = Math.floor(hourIndex / 24);
  const weekend = at.getDay() === 0 || at.getDay() === 6;
  const out: Slot[] = [];
  AGENTS.forEach((a, ai) => {
    // Some days an agent is not used at all; Cursor and OpenCode less often than the rest.
    const dayOn = noise(day, 100 + ai) < (ai < 2 ? 0.9 : 0.55);
    if (!dayOn) return;
    const shape = HOUR_SHAPE[at.getHours()] ?? 0;
    const busy = shape * (weekend ? 0.25 : 1) * (0.4 + noise(hourIndex, ai) * 1.2);
    const volume = a.peak * busy;
    if (volume < 1000) return;
    for (const m of a.models) {
      const tokens = Math.round(volume * m.share);
      if (tokens === 0) continue;
      const [ti, to, tr, tw] = MIX.map((k) => tokens * k) as [number, number, number, number];
      const cost: PriceSplit = m.rates
        ? {
            input_usd: (ti * m.rates[0]) / 1e6,
            output_usd: (to * m.rates[1]) / 1e6,
            cache_read_usd: (tr * m.rates[2]) / 1e6,
            cache_write_usd: (tw * m.rates[3]) / 1e6,
          }
        : { input_usd: 0, output_usd: 0, cache_read_usd: 0, cache_write_usd: 0 };
      const savings = m.rates ? (tr * Math.max(0, m.rates[0] - m.rates[2])) / 1e6 : 0;
      out.push({ agent: ai, model: m, tokens, cost, savings });
    }
  });
  return out;
}

const total = (s: PriceSplit) => s.input_usd + s.output_usd + s.cache_read_usd + s.cache_write_usd;
const zero = (): PriceSplit => ({ input_usd: 0, output_usd: 0, cache_read_usd: 0, cache_write_usd: 0 });
const add = (a: PriceSplit, b: PriceSplit) => {
  a.input_usd += b.input_usd;
  a.output_usd += b.output_usd;
  a.cache_read_usd += b.cache_read_usd;
  a.cache_write_usd += b.cache_write_usd;
};
const change = (now: number, before: number) => (before > 0 ? (now - before) / before : null);

/** Bucket starts for a span: local days, or local hours from the first day's midnight. */
function starts(firstDay: Date, days: number, hourly: boolean, nowMs: number): number[] {
  const out: number[] = [];
  if (hourly) {
    const lastHour = Math.floor(nowMs / HOUR) * HOUR;
    for (let t = firstDay.getTime(); t <= lastHour; t += HOUR) out.push(t);
    return out;
  }
  for (let i = 0; i < days; i++) out.push(new Date(firstDay.getFullYear(), firstDay.getMonth(), firstDay.getDate() + i).getTime());
  return out;
}

/** Every hour from `from` up to (not including) `to`. */
function hours(from: number, to: number): number[] {
  const out: number[] = [];
  for (let t = from; t < to; t += HOUR) out.push(t);
  return out;
}

/** A made-up `PriceView` shaped exactly like the real one. */
export function mockPriceView(request: PricePageRequest, status: PriceStatus): PriceView {
  const days = request.range === "7d" ? 7 : request.range === "30d" ? 30 : 90;
  const hourly = request.hourly && request.range === "7d";
  const empty: PriceView = {
    enabled: status.enabled,
    has_rates: false,
    status,
    range: request.range,
    days,
    hourly,
    step: hourly ? "hour" : "day",
    total_usd: 0,
    cache_savings_usd: 0,
    list_usd: 0,
    savings_share: null,
    split: zero(),
    priced_tokens: 0,
    unpriced_tokens: 0,
    unpriced_share: 0,
    previous: null,
    buckets: [],
    chart_models: [],
    other_models: 0,
    agents: [],
    unpriced: [],
  };
  if (!status.enabled || status.fetched_ms === null) return empty;

  const now = Date.now();
  const today = new Date(now);
  const first = new Date(today.getFullYear(), today.getMonth(), today.getDate() - (days - 1));
  const prevFirst = new Date(first.getFullYear(), first.getMonth(), first.getDate() - days);
  const cur = starts(first, days, hourly, now);
  const prev = hourly ? hours(prevFirst.getTime(), first.getTime()) : starts(prevFirst, days, false, now);
  const ends = (list: number[], i: number, last: number) => list[i + 1] ?? last;
  const curEnd = hourly ? Math.floor(now / HOUR) * HOUR + HOUR : new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1).getTime();
  const isHidden = (ai: number) => request.hidden.includes(AGENTS[ai]?.agent ?? "claude-code");

  // This period.
  const n = cur.length;
  const agentCost = AGENTS.map(() => ({ priced: 0, unpriced: 0, cost: 0, savings: 0, series: new Array<number>(n).fill(0), savSeries: new Array<number>(n).fill(0) }));
  const models = new Map<string, { key: string; names: Map<string, number>; byAgent: number[]; cost: number; tokens: number; reason: UnpricedReason | null }>();
  const raw = cur.map((start, i) => {
    const b = { cost: zero(), savings: 0, unpriced: 0, agents: AGENTS.map(() => ({ cost: 0, savings: 0, priced: false })), models: new Map<string, number>() };
    for (const h of hours(start, Math.min(ends(cur, i, curEnd), now + 1))) {
      for (const s of hourSlots(h)) {
        const ac = agentCost[s.agent];
        if (!ac) continue;
        const c = total(s.cost);
        if (s.model.rates) {
          ac.priced += s.tokens;
          ac.cost += c;
          ac.savings += s.savings;
          ac.series[i] = (ac.series[i] ?? 0) + c;
          ac.savSeries[i] = (ac.savSeries[i] ?? 0) + s.savings;
        } else ac.unpriced += s.tokens;
        if (isHidden(s.agent)) continue;
        const key = s.model.key ?? s.model.name;
        const m = models.get(key) ?? { key, names: new Map(), byAgent: AGENTS.map(() => 0), cost: 0, tokens: 0, reason: s.model.reason ?? null };
        m.names.set(s.model.name, (m.names.get(s.model.name) ?? 0) + s.tokens);
        m.byAgent[s.agent] = (m.byAgent[s.agent] ?? 0) + s.tokens;
        m.tokens += s.tokens;
        models.set(key, m);
        if (!s.model.rates) {
          b.unpriced += s.tokens;
          continue;
        }
        m.cost += c;
        add(b.cost, s.cost);
        b.savings += s.savings;
        const ba = b.agents[s.agent];
        if (ba) {
          ba.cost += c;
          ba.savings += s.savings;
          ba.priced = true;
        }
        b.models.set(key, (b.models.get(key) ?? 0) + c);
      }
    }
    return { start, ...b };
  });

  // The period before, at the same step (each agent's sum regardless of hiding).
  const agentPrev = AGENTS.map(() => 0);
  const prevBuckets = prev.map((start, i) => {
    let cost = 0;
    let savings = 0;
    const end = ends(prev, i, first.getTime());
    for (const h of hours(start, end)) {
      for (const s of hourSlots(h)) {
        if (!s.model.rates) continue;
        const ac = agentPrev[s.agent];
        if (ac !== undefined) agentPrev[s.agent] = ac + total(s.cost);
        if (isHidden(s.agent)) continue;
        cost += total(s.cost);
        savings += s.savings;
      }
    }
    return { cost, savings };
  });

  const sorted = [...models.values()].sort((a, b) => b.cost - a.cost || b.tokens - a.tokens || a.key.localeCompare(b.key));
  const most = (m: Map<string, number>) => [...m.entries()].sort((a, b) => b[1] - a[1])[0]?.[0] ?? "";
  const lead = (byAgent: number[]) => {
    let best = -1;
    byAgent.forEach((v, i) => {
      if (v > 0 && (best < 0 || v > (byAgent[best] ?? 0))) best = i;
    });
    return best < 0 ? null : (AGENTS[best]?.agent ?? null);
  };
  const priced = sorted.filter((m) => m.reason === null);
  const chartModels: PriceChartModel[] = [];
  for (const m of priced.slice(0, 5)) {
    const l = lead(m.byAgent);
    chartModels.push({ key: m.key, label: most(m.names), lead: l, shade: Math.min(3, chartModels.filter((c) => c.lead === l).length) });
  }

  const prevTotal = prevBuckets.reduce((s, b) => s + b.cost, 0);
  let acc = 0;
  let prevAcc = 0;
  const buckets: PriceBucket[] = raw.map((b, i) => {
    const cost = total(b.cost);
    acc += cost;
    const named = chartModels.map((c) => b.models.get(c.key) ?? 0);
    const all = [...b.models.values()].reduce((s, v) => s + v, 0);
    return {
      start_ms: b.start,
      current: i === n - 1,
      cost_usd: cost,
      split: b.cost,
      cache_savings_usd: b.savings,
      list_usd: cost + b.savings,
      cumulative_usd: acc,
      previous_usd: prevBuckets[i]?.cost ?? null,
      unpriced_tokens: b.unpriced,
      agents: b.agents.flatMap((a, ai) => (a.priced ? [{ agent: AGENTS[ai]?.agent ?? "claude-code", cost_usd: a.cost, cache_savings_usd: a.savings }] : [])),
      models: named,
      other_models_usd: Math.max(0, all - named.reduce((s, v) => s + v, 0)),
    };
  });

  const split = zero();
  let savings = 0;
  let unpricedTokens = 0;
  for (const b of raw) {
    add(split, b.cost);
    savings += b.savings;
    unpricedTokens += b.unpriced;
  }
  const pricedTokens = sorted.filter((m) => m.reason === null).reduce((s, m) => s + m.tokens, 0);
  const totalUsd = total(split);

  const agents: PriceAgent[] = AGENTS.flatMap((a, ai) => {
    const c = agentCost[ai];
    if (!c || c.priced + c.unpriced === 0) return [];
    const before = agentPrev[ai] ?? 0;
    const previous = before > 0 ? before : null;
    return [
      {
        agent: a.agent,
        label: a.label,
        hidden: request.hidden.includes(a.agent),
        tokens: c.priced + c.unpriced,
        unpriced_tokens: c.unpriced,
        cost_usd: c.priced > 0 ? c.cost : null,
        cache_savings_usd: c.savings,
        previous_usd: previous,
        change: previous === null ? null : change(c.cost, previous),
        series: c.series,
        savings_series: c.savSeries,
      },
    ];
  });

  const unpriced: UnpricedModel[] = sorted
    .filter((m) => m.reason !== null)
    .sort((a, b) => b.tokens - a.tokens)
    .map((m) => ({
      key: m.key,
      model: most(m.names),
      reason: m.reason ?? "not-listed",
      agents: m.byAgent.flatMap((v, i) => (v > 0 ? [AGENTS[i]?.agent ?? "claude-code"] : [])),
      tokens: m.tokens,
    }));

  return {
    ...empty,
    has_rates: true,
    total_usd: totalUsd,
    cache_savings_usd: savings,
    list_usd: totalUsd + savings,
    savings_share: pricedTokens > 0 && totalUsd + savings > 0 ? savings / (totalUsd + savings) : null,
    split,
    priced_tokens: pricedTokens,
    unpriced_tokens: unpricedTokens,
    unpriced_share: pricedTokens + unpricedTokens > 0 ? unpricedTokens / (pricedTokens + unpricedTokens) : 0,
    previous: {
      from_ms: prevFirst.getTime(),
      to_ms: first.getTime(),
      total_usd: prevTotal,
      cache_savings_usd: prevBuckets.reduce((s, b) => s + b.savings, 0),
      change: change(totalUsd, prevTotal),
      buckets: prevBuckets.map((b) => ({ cost_usd: b.cost, cumulative_usd: (prevAcc += b.cost) })),
    },
    buckets,
    chart_models: chartModels,
    other_models: Math.max(0, priced.length - chartModels.length),
    agents,
    unpriced,
  };
}
