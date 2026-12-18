// Fixture for the Usage page (`get_usage_page`) under `pnpm dev`: a seeded, repeatable
// week of four agents that fills every field `usage_page::UsagePage` carries, so the
// page can be styled without the tray app. Dev only (imported by `mock.ts`).

import type {
  AgentCount,
  KnownAgentId,
  TokenKind,
  TokenTotals,
  UsageAgentCard,
  UsageCount,
  UsageHeatRow,
  UsageLimits,
  UsagePage,
  UsagePageBucket,
  UsagePageGroup,
  UsagePageRequest,
  UsageRange,
} from "../types";

interface Profile {
  id: KnownAgentId;
  label: string;
  /** Relative size against Claude Code. */
  weight: number;
  /** Share of each kind in this agent's tokens (sums to 1). */
  mix: Record<TokenKind, number>;
  /** Reasoning as a share of output. */
  reasoning: number;
  models: readonly (readonly [string, number])[];
  /** Share per project index in `PROJECTS`. */
  projects: readonly number[];
  /** Chance of a bucket with no use at all. */
  idle: number;
}

const PROFILES: readonly Profile[] = [
  {
    id: "claude-code",
    label: "Claude Code",
    weight: 1,
    mix: { input: 0.008, cache_read: 0.915, cache_write: 0.055, output: 0.022 },
    reasoning: 0,
    models: [
      ["claude-fable-5-2", 0.71],
      ["claude-sonnet-5-5", 0.24],
      ["claude-haiku-5-5", 0.05],
    ],
    projects: [0.42, 0.21, 0.14, 0.11, 0.07, 0.05, 0],
    idle: 0.08,
  },
  {
    id: "codex",
    label: "Codex",
    weight: 0.46,
    mix: { input: 0.06, cache_read: 0.86, cache_write: 0, output: 0.08 },
    reasoning: 0.42,
    models: [["gpt-5.5-codex", 1]],
    projects: [0.18, 0.44, 0.08, 0, 0.3, 0, 0],
    idle: 0.25,
  },
  {
    id: "cursor",
    label: "Cursor",
    weight: 0.2,
    mix: { input: 0.12, cache_read: 0.8, cache_write: 0.04, output: 0.04 },
    reasoning: 0,
    models: [
      ["auto", 0.62],
      ["claude-sonnet-5-5", 0.38],
    ],
    // Cursor's account events name no folder.
    projects: [0, 0, 0, 0, 0, 0, 1],
    idle: 0.35,
  },
  {
    id: "gemini-cli",
    label: "Gemini CLI",
    weight: 0.3,
    mix: { input: 0.05, cache_read: 0.88, cache_write: 0, output: 0.07 },
    reasoning: 0.25,
    models: [
      ["gemini-3-pro", 0.8],
      ["gemini-3-flash", 0.2],
    ],
    projects: [0.1, 0, 0.55, 0.35, 0, 0, 0],
    idle: 0.5,
  },
];

const PROJECTS: readonly (readonly [key: string, label: string, detail: string | null])[] = [
  ["/Users/demo/code/yardmaster", "yardmaster", "~/code/yardmaster"],
  ["/Users/demo/code/checkout-api", "checkout-api", "~/code/checkout-api"],
  ["/Users/demo/code/design-system", "design-system", "~/code/design-system"],
  ["/Users/demo/code/marketing-site", "marketing-site", "~/code/marketing-site"],
  ["/Users/demo/code/data-pipeline", "data-pipeline", "~/code/data-pipeline"],
  ["/Users/demo/scratch", "scratch", "~/scratch"],
  ["", "No folder recorded", null],
];

const KINDS: readonly TokenKind[] = ["input", "cache_read", "cache_write", "output"];
const COUNT_KINDS: Record<UsageCount, readonly TokenKind[]> = {
  all: KINDS,
  "no-cache-reads": ["input", "cache_write", "output"],
  fresh: ["input", "output"],
  output: ["output"],
};
const PRICE_DAYS: Record<UsageRange, number> = { "24h": 1, "7d": 7, "30d": 30, "90d": 90, all: 0 };
const HOUR_MS = 3_600_000;

/** Work-hours shape of a day: quiet at night, busy late morning and afternoon. */
const HOUR_SHAPE = Array.from({ length: 24 }, (_, h) => {
  if (h < 7) return 0.02;
  if (h < 9) return 0.3;
  if (h < 12) return 1;
  if (h < 13) return 0.55;
  if (h < 18) return 0.9;
  if (h < 22) return 0.35;
  return 0.08;
});
const SHAPE_SUM = HOUR_SHAPE.reduce((a, b) => a + b, 0);

/** mulberry32: a small seeded generator so the fixture is the same on every load. */
function seeded(seed: number): () => number {
  let s = seed >>> 0;
  return () => {
    s = (s + 0x6d2b79f5) >>> 0;
    let t = s;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4_294_967_296;
  };
}

const zero = (): TokenTotals => ({ input: 0, cache_read: 0, cache_write: 0, output: 0, reasoning: 0 });
const add = (a: TokenTotals, b: TokenTotals) => {
  for (const k of [...KINDS, "reasoning"] as const) a[k] += b[k];
};
const scale = (t: TokenTotals, f: number): TokenTotals => ({
  input: Math.round(t.input * f),
  cache_read: Math.round(t.cache_read * f),
  cache_write: Math.round(t.cache_write * f),
  output: Math.round(t.output * f),
  reasoning: Math.round(t.reasoning * f),
});
const weekdayOf = (ms: number) => (new Date(ms).getDay() + 6) % 7;

/** Bucket starts, oldest first, and the step (as `usage_detail::layout`). */
function layout(range: UsageRange, now: Date): { step: UsagePage["step"]; starts: number[] } {
  if (range === "24h") {
    const top = new Date(now);
    top.setMinutes(0, 0, 0);
    return { step: "hour", starts: Array.from({ length: 24 }, (_, i) => top.getTime() - (23 - i) * HOUR_MS) };
  }
  if (range === "all") {
    return {
      step: "month",
      starts: Array.from({ length: 9 }, (_, i) => new Date(now.getFullYear(), now.getMonth() - (8 - i), 1).getTime()),
    };
  }
  const days = range === "7d" ? 7 : range === "30d" ? 30 : 90;
  return {
    step: "day",
    starts: Array.from({ length: days }, (_, i) => new Date(now.getFullYear(), now.getMonth(), now.getDate() - (days - 1 - i)).getTime()),
  };
}

/** Tokens and sessions per agent per bucket, all kinds, before any filter. */
function generate(step: UsagePage["step"], starts: readonly number[]) {
  const base = step === "hour" ? 2.2e6 : step === "day" ? 26e6 : 520e6;
  return PROFILES.map((p, a) => {
    const rnd = seeded(7919 * (a + 1) + starts.length);
    return starts.map((start) => {
      const d = new Date(start);
      const weekend = step === "day" && (d.getDay() === 0 || d.getDay() === 6);
      const shape = step === "hour" ? (HOUR_SHAPE[d.getHours()] ?? 0) : weekend ? 0.18 : 1;
      if (rnd() < p.idle) return { tokens: zero(), sessions: 0 };
      const total = base * p.weight * shape * (0.35 + rnd() * 1.1);
      const tokens: TokenTotals = {
        input: Math.round(total * p.mix.input),
        cache_read: Math.round(total * p.mix.cache_read),
        cache_write: Math.round(total * p.mix.cache_write),
        output: Math.round(total * p.mix.output),
        reasoning: Math.round(total * p.mix.output * p.reasoning),
      };
      const sessions = total < 1 ? 0 : Math.max(1, Math.round(total / (step === "hour" ? 3e6 : 7e6)));
      return { tokens, sessions };
    });
  });
}

export function mockUsagePage(request: UsagePageRequest, limits: UsageLimits[]): UsagePage {
  const now = new Date();
  const { step, starts } = layout(request.range, now);
  const kinds = COUNT_KINDS[request.count];
  const counted = (t: TokenTotals) => kinds.reduce((s, k) => s + t[k], 0);
  const hit = (t: TokenTotals) => {
    const base = t.input + t.cache_read + t.cache_write;
    return base > 0 ? t.cache_read / base : null;
  };
  /** Cache hit on a row: only when Count counts cache reads and there are some (as `row_hit`). */
  const rowHit = (t: TokenTotals) => (kinds.includes("cache_read") && t.cache_read > 0 ? hit(t) : null);
  const data = generate(step, starts);
  const shown = PROFILES.map((p) => !request.hidden.includes(p.id));
  const shownIdx = PROFILES.flatMap((_, a) => (shown[a] ? [a] : []));

  const buckets: UsagePageBucket[] = starts.map((start, i) => {
    const tokens = zero();
    let sessions = 0;
    const agents: AgentCount[] = [];
    for (const a of shownIdx) {
      const cell = data[a]?.[i];
      if (!cell) continue;
      add(tokens, cell.tokens);
      sessions += cell.sessions;
      agents.push({ agent: PROFILES[a]?.id ?? "other", counted: counted(cell.tokens) });
    }
    return { start_ms: start, current: i === starts.length - 1, counted: counted(tokens), sessions, tokens, agents, cache_hit: rowHit(tokens) };
  });

  const agentTotals = PROFILES.map((_, a) => {
    const t = zero();
    let sessions = 0;
    for (const cell of data[a] ?? []) {
      add(t, cell.tokens);
      sessions += cell.sessions;
    }
    return { tokens: t, sessions, counted: counted(t) };
  });
  const everyone = agentTotals.reduce((s, x) => s + x.counted, 0);
  const cards: UsageAgentCard[] = PROFILES.map((p, a) => {
    const total = agentTotals[a] ?? { counted: 0, sessions: 0 };
    return {
      agent: p.id,
      label: p.label,
      counted: total.counted,
      sessions: total.sessions,
      share: everyone > 0 ? total.counted / everyone : null,
      model: total.counted > 0 ? (p.models[0]?.[0] ?? null) : null,
      series: (data[a] ?? []).map((c) => counted(c.tokens)),
      hidden: !shown[a],
    };
  }).filter((c) => c.counted > 0 || limits.some((l) => l.agent === c.agent));

  const running = shownIdx.flatMap((a) => {
    let sum = 0;
    const values = (data[a] ?? []).map((c) => (sum += counted(c.tokens)));
    const p = PROFILES[a];
    return p && sum > 0 ? [{ agent: p.id, label: p.label, values }] : [];
  });

  // Weekday × hour: hour buckets land in their cell, days and months spread over the day's shape.
  const grid = Array.from({ length: 7 }, () => Array.from({ length: 24 }, () => PROFILES.map(() => 0)));
  starts.forEach((start, i) => {
    for (const a of shownIdx) {
      const n = counted(data[a]?.[i]?.tokens ?? zero());
      if (n === 0) continue;
      if (step === "hour") {
        const d = new Date(start);
        const cell = grid[weekdayOf(start)]?.[d.getHours()];
        if (cell) cell[a] = (cell[a] ?? 0) + n;
        continue;
      }
      // A month spreads over every weekday; a day over its own.
      const days = step === "month" ? [0, 1, 2, 3, 4, 5, 6] : [weekdayOf(start)];
      for (const w of days) {
        const weight = step === "month" ? (w >= 5 ? 0.3 : 1) / 5.6 : 1;
        HOUR_SHAPE.forEach((s, h) => {
          const cell = grid[w]?.[h];
          if (cell) cell[a] = (cell[a] ?? 0) + Math.round((n * weight * s) / SHAPE_SUM);
        });
      }
    }
  });
  const cellSum = (c: number[]) => c.reduce((s, x) => s + x, 0);
  const max = Math.max(0, ...grid.flat().map(cellSum));
  const heat: UsageHeatRow[] = grid.map((row, weekday) => ({
    weekday,
    cells: row.map((c, hour) => {
      const v = cellSum(c);
      return {
        hour,
        counted: v,
        step: v === 0 || max === 0 ? -1 : Math.min(4, Math.floor(Math.sqrt(v / max) * 5)),
        agents: PROFILES.flatMap((p, a) => ((c[a] ?? 0) > 0 ? [{ agent: p.id, counted: c[a] ?? 0 }] : [])),
      };
    }),
  }));
  let busiest: UsagePage["kpis"]["busiest"] = null;
  heat.forEach((row) =>
    row.cells.forEach((c) => {
      if (c.counted > 0 && (!busiest || c.counted > busiest.counted)) busiest = { weekday: row.weekday, hour: c.hour, counted: c.counted };
    }),
  );

  /** Group rows by a share table: `shares(a)` gives each group's share of agent `a`. */
  const groups = (keys: readonly (readonly [string, string, string | null])[], shares: (a: number) => readonly number[]): UsagePageGroup[] =>
    keys
      .map(([key, label, detail], g) => {
        const tokens = zero();
        let sessions = 0;
        const agents: AgentCount[] = [];
        const series = starts.map(() => 0);
        for (const a of shownIdx) {
          const f = shares(a)[g] ?? 0;
          if (f === 0) continue;
          const t = zero();
          (data[a] ?? []).forEach((c, i) => {
            const part = scale(c.tokens, f);
            add(t, part);
            series[i] = (series[i] ?? 0) + counted(part);
            sessions += c.sessions > 0 ? Math.max(1, Math.round(c.sessions * f)) : 0;
          });
          add(tokens, t);
          agents.push({ agent: PROFILES[a]?.id ?? "other", counted: counted(t) });
        }
        const lead = agents.reduce<AgentCount | null>((best, x) => (!best || x.counted > best.counted ? x : best), null);
        return { key, label, detail, counted: counted(tokens), sessions, tokens, cache_hit: rowHit(tokens), lead: lead?.agent ?? null, agents, series };
      })
      .filter((g) => g.counted > 0)
      .sort((a, b) => b.counted - a.counted);

  const modelNames = [...new Set(PROFILES.flatMap((p) => p.models.map(([m]) => m)))];
  const models = groups(
    modelNames.map((m) => [m, m, null] as const),
    (a) => modelNames.map((m) => PROFILES[a]?.models.find(([x]) => x === m)?.[1] ?? 0),
  );
  const projects = groups(PROJECTS, (a) => PROFILES[a]?.projects ?? []);

  const shownTotals = zero();
  let sessions = 0;
  for (const a of shownIdx) {
    add(shownTotals, agentTotals[a]?.tokens ?? zero());
    sessions += agentTotals[a]?.sessions ?? 0;
  }
  const total = counted(shownTotals);
  const all = KINDS.reduce((s, k) => s + shownTotals[k], 0);
  const previous = request.range === "all" ? null : Math.round(total * (0.78 + seeded(starts.length)() * 0.4));

  return {
    step,
    kinds: [...kinds],
    kpis: {
      counted: total,
      previous,
      change: previous ? total / previous - 1 : null,
      sessions,
      per_session: sessions > 0 ? total / sessions : null,
      cache_hit: hit(shownTotals),
      output: shownTotals.output,
      output_share: all > 0 ? shownTotals.output / all : null,
      reasoning: shownTotals.reasoning,
      busiest,
    },
    buckets,
    agents: cards,
    running,
    heat,
    projects,
    models,
    limits,
    untracked: ["Antigravity keeps no token counts on disk; its use is not in these numbers."],
    price_days: PRICE_DAYS[request.range],
  };
}
