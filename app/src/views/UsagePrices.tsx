import { useEffect, useRef, useState, type ReactNode } from "react";
import { BarStrip, ChartTip, Curves, StackedColumns, type StackPart, type TipContent, type TipRow } from "../components/charts";
import { PricesConsent, fetchedLabel, usePriceStatus } from "../components/PricesSheet";
import { Segmented } from "../components/Segmented";
import { Section } from "../components/UsageSection";
import { HERO } from "../components/UsageKpis";
import { Button, SkeletonRows, vendorColor } from "../components/ui";
import { useT, type TKey } from "../i18n";
import { bucketLabel, fmtChange, fmtPct, fmtTok, fmtUsd, fmtUsdAxis } from "../lib/format";
import { getPriceView, refreshPrices } from "../lib/ipc";
import {
  agentId,
  KNOWN_AGENTS,
  type KnownAgentId,
  type PriceAgent,
  type PriceBucket,
  type PriceChartModel,
  type PriceRange,
  type PriceSplit,
  type PriceView,
  type UnpricedReason,
} from "../types";

const RANGES: readonly { value: PriceRange; label: TKey; title: TKey }[] = [
  { value: "7d", label: "usage.page.range.7d", title: "usage.page.range.7dTitle" },
  { value: "30d", label: "usage.page.range.30d", title: "usage.page.range.30dTitle" },
  { value: "90d", label: "usage.page.range.90d", title: "usage.page.range.90dTitle" },
];

type Split = "agent" | "model" | "kind";

/** Token kinds bottom-up, as four steps of ink (`--kind-1..4`). */
const KINDS: readonly { field: keyof PriceSplit; label: TKey; color: string }[] = [
  { field: "output_usd", label: "usage.prices.kind.output", color: "var(--kind-1)" },
  { field: "cache_write_usd", label: "usage.prices.kind.cacheWrite", color: "var(--kind-2)" },
  { field: "cache_read_usd", label: "usage.prices.kind.cacheRead", color: "var(--kind-3)" },
  { field: "input_usd", label: "usage.prices.kind.input", color: "var(--kind-4)" },
];

const REASONS: Record<UnpricedReason, TKey> = {
  "no-model": "usage.prices.reason.noModel",
  "not-a-model": "usage.prices.reason.notAModel",
  alias: "usage.prices.reason.alias",
  "not-listed": "usage.prices.reason.notListed",
};

/** How far a model's colour is mixed into the surface, by its `shade`. */
const SHADE = [100, 62, 38, 22] as const;
const OTHER_COLOR = "var(--kind-3)";

const isKnown = (id: string): id is KnownAgentId => KNOWN_AGENTS.some((a) => a.value === id);

function modelColor(m: PriceChartModel): string {
  const base = m.lead === null ? "var(--muted-foreground)" : vendorColor(agentId(m.lead));
  const pct = SHADE[Math.min(3, m.shade)] ?? 100;
  return pct === 100 ? base : `color-mix(in oklab, ${base} ${pct}%, var(--background))`;
}

/** An estimate as an element: a quieter ≈ before the amount. */
function Est({ usd, big = false }: { usd: number; big?: boolean }) {
  const { lang } = useT();
  return (
    <span>
      <span className={`mr-[0.18em] font-normal text-muted-foreground ${big ? "align-[0.28em] text-figure" : ""}`}>≈</span>
      {fmtUsd(usd, lang)}
    </span>
  );
}

/** "unpriced" with a hollow dot: never $0 for tokens without a list price. */
function Unpriced() {
  const { t } = useT();
  return (
    <span className="whitespace-nowrap font-sans text-fine text-muted-foreground" title={t("usage.prices.unpricedTitle")}>
      <span aria-hidden className="mr-[5px] inline-block h-[7px] w-[7px] rounded-full shadow-[inset_0_0_0_1.25px_var(--muted-foreground)]" />
      {t("usage.prices.unpriced")}
    </span>
  );
}

/** A quiet text button (the compare switch, Show all agents). */
function QuietButton({
  children,
  onClick,
  pressed,
  disabled = false,
  title,
}: {
  children: ReactNode;
  onClick: () => void;
  pressed?: boolean;
  disabled?: boolean;
  title?: string;
}) {
  return (
    <button
      type="button"
      aria-pressed={pressed}
      disabled={disabled}
      title={title}
      onClick={onClick}
      className="whitespace-nowrap rounded-sm px-[7px] py-[3px] text-fine text-muted-foreground transition-colors hover:bg-muted hover:text-foreground disabled:opacity-40 disabled:hover:bg-transparent disabled:hover:text-muted-foreground aria-pressed:bg-muted aria-pressed:text-foreground"
    >
      {children}
    </button>
  );
}

/**
 * Usage → Estimated prices: what the agents' tokens would cost at API list price over
 * 7, 30, or 90 days (7 days also by hour). Three figures, the period as stacked bars
 * with the period before as ticks, the running total against the period before beside
 * the cache savings band, one strip per agent (a click shows only that agent), and the
 * tokens without a list price. Every number comes from Rust (`pricing_view.rs`,
 * command `get_price_view`), computed when asked and never stored; this only lays it
 * out. While prices are off the page says so and offers the consent sheet.
 */
export function UsagePrices({
  initial,
  hidden,
  setHidden,
  onBack,
}: {
  initial: { range: PriceRange; hourly: boolean };
  /** Shared with the Usage page, so hiding an agent here hides it there too. */
  hidden: KnownAgentId[];
  setHidden: (next: KnownAgentId[]) => void;
  onBack: () => void;
}) {
  const { t, lang } = useT();
  const [status, setStatus, statusError] = usePriceStatus();
  const [range, setRange] = useState<PriceRange>(initial.range);
  const [hourly, setHourly] = useState(initial.hourly);
  const [split, setSplit] = useState<Split>("agent");
  const [compare, setCompare] = useState(true);
  const [view, setView] = useState<PriceView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [downloadError, setDownloadError] = useState<string | null>(null);
  const [updating, setUpdating] = useState(false);
  const [consent, setConsent] = useState(false);
  const [retry, setRetry] = useState(0);
  const enabled = status?.enabled ?? false;
  const fetched = status?.fetched_ms ?? null;
  const hiddenKey = hidden.join(",");

  useEffect(() => {
    if (!enabled) return;
    let live = true;
    setError(null);
    getPriceView({ range, hourly, hidden })
      .then((v) => live && setView(v))
      .catch((e: unknown) => live && setError(String(e)));
    return () => {
      live = false;
    };
    // `hidden` is read through its joined key so a new array with the same agents does not refetch.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enabled, fetched, range, hourly, hiddenKey, retry]);

  const update = () => {
    setUpdating(true);
    setDownloadError(null);
    refreshPrices()
      .then(setStatus)
      .catch((e: unknown) => setDownloadError(String(e)))
      .finally(() => setUpdating(false));
  };
  const working = updating || (status?.refreshing ?? false);

  const header = (
    <header className="flex items-start gap-3 px-5 pt-4 pb-2">
      <nav className="flex min-w-0 flex-1 items-baseline gap-2 text-port font-semibold tracking-[-0.02em]">
        <button type="button" onClick={onBack} title={t("usage.prices.back")} className="rounded-sm text-muted-foreground transition-colors hover:text-foreground">
          {t("usage.view.title")}
        </button>
        <span aria-hidden className="font-normal text-muted-foreground">
          /
        </span>
        <h1 className="min-w-0 truncate text-foreground">{t("usage.prices.title")}</h1>
      </nav>
      <div className="flex shrink-0 items-center gap-1.5">
        <Segmented<PriceRange>
          value={range}
          onChange={setRange}
          label={t("usage.page.range.label")}
          size="sm"
          options={RANGES.map((r) => ({ value: r.value, label: t(r.label), title: t(r.title) }))}
        />
      </div>
    </header>
  );

  const ratesLine =
    status && enabled ? (
      <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1 px-5 pb-0.5 text-fine text-muted-foreground">
        <span className="font-semibold text-foreground">{t("usage.prices.estimated")}</span>
        <span>{t("usage.prices.notWhatYouPay")}</span>
        <span className="flex-1" />
        <span className="whitespace-nowrap" title={status.source}>
          {status.fetched_ms ? t("usage.prices.ratesLine", { when: fetchedLabel(status.fetched_ms, lang), count: status.entries.toLocaleString(lang) }) : t("usage.prices.noRates")}
        </span>
        {status.error && !working && (
          <span className="whitespace-nowrap text-level-over" title={status.error}>
            ⚠ {t("usage.prices.updateFailed")}
          </span>
        )}
        <button
          type="button"
          onClick={update}
          disabled={working}
          className="-mx-[5px] -my-px whitespace-nowrap rounded-xs px-[5px] py-px text-fine text-primary-ink hover:bg-muted disabled:bg-transparent disabled:text-muted-foreground"
        >
          {working ? <span className="shimmer">{t("usage.prices.downloading")}</span> : t("usage.prices.update")}
        </button>
      </div>
    ) : status && status.fetched_ms === null ? (
      <p className="px-5 pb-0.5 text-fine text-muted-foreground">{t("usage.prices.off.rates")}</p>
    ) : null;

  const problem = error ?? downloadError ?? statusError;
  // Retry what failed: the download again when that is the problem, else the view.
  // Only a download retry waits for a running download to end.
  const retryDownload = !error && downloadError !== null;
  const retryProblem = retryDownload ? update : () => setRetry((n) => n + 1);
  let body: ReactNode;
  if (!status) body = problem ? null : <SkeletonRows count={5} />;
  else if (!enabled) body = <OffPage onTurnOn={() => setConsent(true)} />;
  else if (!view) body = problem ? null : <SkeletonRows count={5} />;
  else if (!view.has_rates) body = <p className="pt-4 text-body text-muted-foreground">{working ? t("usage.prices.downloading") : t("usage.prices.noRates")}</p>;
  else
    body = (
      <PriceBody
        view={view}
        hidden={hidden}
        setHidden={setHidden}
        split={split}
        setSplit={setSplit}
        compare={compare}
        setCompare={setCompare}
        setHourly={setHourly}
      />
    );

  return (
    <div className="flex h-full flex-col">
      {header}
      {ratesLine}
      <main className="scroll @container flex-1 overflow-y-auto px-5 pt-2 pb-6">
        {problem && enabled && (
          <div className="mb-2 flex items-center gap-2 rounded-sm bg-destructive/10 px-2.5 py-1.5 text-meta text-destructive-ink">
            <span className="mr-auto [text-wrap:pretty]">{problem}</span>
            <Button size="sm" onClick={retryProblem} disabled={retryDownload && working}>
              {t("common.retry")}
            </Button>
          </div>
        )}
        <div className={`transition-opacity duration-150 ${view && view.range === range && (view.hourly === (hourly && range === "7d")) ? "" : "opacity-60"}`}>{body}</div>
      </main>
      {consent && <PricesConsent onClose={() => setConsent(false)} onEnabled={() => setConsent(false)} />}
    </div>
  );
}

function PriceBody({
  view,
  hidden,
  setHidden,
  split,
  setSplit,
  compare,
  setCompare,
  setHourly,
}: {
  view: PriceView;
  hidden: KnownAgentId[];
  setHidden: (next: KnownAgentId[]) => void;
  split: Split;
  setSplit: (s: Split) => void;
  compare: boolean;
  setCompare: (c: boolean) => void;
  setHourly: (h: boolean) => void;
}) {
  const { t, lang } = useT();
  const est = (v: number) => `≈ ${fmtUsd(v, lang)}`;
  const ids = view.agents.map((a) => agentId(a.agent)).filter(isKnown);
  const shown = ids.filter((id) => !hidden.includes(id));
  const solo = ids.length > 1 && shown.length === 1 ? (shown[0] ?? null) : null;
  const toggle = (id: string) => {
    if (!isKnown(id)) return;
    setHidden(hidden.includes(id) ? hidden.filter((x) => x !== id) : [...hidden, id]);
  };
  const soloOn = (id: string) => {
    if (!isKnown(id)) return;
    setHidden(solo === id ? [] : ids.filter((x) => x !== id));
  };

  const day = (ms: number) => bucketLabel("day", ms, lang).short;
  const first = view.buckets[0];
  const last = view.buckets[view.buckets.length - 1];
  const from = first ? day(first.start_ms) : "";
  const to = last ? day(last.start_ms) : "";
  const prev = view.previous;
  const prevRange = prev ? { from: day(prev.from_ms), to: day(prev.to_ms - 1) } : null;

  return (
    <>
      <div className="mt-2 flex flex-wrap items-center gap-x-1.5 gap-y-2">
        <span className="mr-1 text-fine text-muted-foreground">{t("usage.page.controls.agents")}</span>
        {view.agents.map((a) => (
          <PriceChip key={agentId(a.agent)} agent={a} onToggle={() => toggle(agentId(a.agent))} />
        ))}
        <span className="flex-1" />
        {hidden.length > 0 && <QuietButton onClick={() => setHidden([])}>{t("usage.prices.showAll")}</QuietButton>}
      </div>

      <div className="mt-[26px] grid max-w-[900px] grid-cols-1 gap-x-7 gap-y-[18px] @2xl:grid-cols-3">
        <Kpi
          label={t("usage.prices.kpi.period")}
          figure={<Est usd={view.total_usd} big />}
          detail={
            view.unpriced_tokens > 0
              ? t("usage.prices.kpi.rangeUnpriced", { from, to, tokens: fmtTok(view.unpriced_tokens, lang) })
              : t("usage.prices.kpi.range", { from, to })
          }
        />
        <Kpi
          label={t("usage.prices.kpi.before", { days: view.days })}
          figure={prev && prev.change !== null ? <Est usd={prev.total_usd} big /> : <span className="text-muted-foreground">—</span>}
          detail={
            !prev || !prevRange
              ? t("usage.prices.kpi.beforeNone")
              : prev.change === null
                ? t("usage.prices.kpi.beforeZero", prevRange)
                : t("usage.prices.kpi.beforeDetail", { change: fmtChange(prev.change, lang), ...prevRange })
          }
        />
        <Kpi
          label={t("usage.prices.kpi.saved")}
          figure={<Est usd={view.cache_savings_usd} big />}
          detail={
            view.savings_share !== null && view.cache_savings_usd > 0
              ? t("usage.prices.kpi.savedDetail", { percent: fmtPct(view.savings_share, lang) })
              : t("usage.prices.kpi.savedNone")
          }
        />
      </div>

      <Bars view={view} split={split} setSplit={setSplit} compare={compare} setCompare={setCompare} setHourly={setHourly} />

      <div className="grid grid-cols-1 gap-x-14 @4xl:grid-cols-2">
        <Section title={t("usage.prices.running.title")} sub={view.hourly ? t("usage.prices.running.subHour") : t("usage.prices.running.subDay")}>
          <Running view={view} />
        </Section>
        <Section title={t("usage.prices.savings.title")} sub={view.hourly ? t("usage.prices.savings.subHour") : t("usage.prices.savings.subDay")}>
          <CmpLine>
            <span>
              <span aria-hidden className="mr-1.5 inline-block h-2 w-3 rounded-[2px] bg-[color-mix(in_oklab,var(--primary)_35%,transparent)]" />
              {t("usage.prices.savings.saved")} <CmpValue>{est(view.cache_savings_usd)}</CmpValue>
            </span>
            <span>{t("usage.prices.savings.between")}</span>
          </CmpLine>
          <Curves
            series={[
              { key: "list", label: t("usage.prices.savings.list"), values: view.buckets.map((b) => b.list_usd), color: "var(--muted-foreground)", width: 1.25 },
              { key: "estimate", label: t("usage.prices.savings.estimate"), values: view.buckets.map((b) => b.cost_usd), color: "var(--foreground)", width: 1.5 },
            ]}
            band="var(--primary)"
            height={150}
            axisLabel={(v) => fmtUsdAxis(v, lang)}
            valueLabel={est}
            labels={view.buckets.map((b) => day(b.start_ms))}
            titles={view.buckets.map((b) => bucketLabel(view.step, b.start_ms, lang).long)}
            emptyText={t("usage.prices.bars.empty")}
            aria={t("usage.prices.savings.aria")}
            notes={(i) => {
              const b = view.buckets[i];
              return b && b.list_usd > 0 ? [[t("usage.prices.tip.saved"), `${est(b.cache_savings_usd)} · ${fmtPct(b.cache_savings_usd / b.list_usd, lang)}`]] : [];
            }}
          />
        </Section>
      </div>

      <Section title={t("usage.prices.agents.title")} sub={t("usage.prices.agents.sub")}>
        <Multiples view={view} solo={solo} onSolo={soloOn} />
      </Section>

      <Section title={t("usage.prices.unpricedBlock.title")} sub={t("usage.prices.unpricedBlock.sub")}>
        <UnpricedBlock view={view} />
      </Section>

      <div className="mt-11 pt-[11px] text-fine text-muted-foreground shadow-[inset_0_1px_0_var(--border)]">
        <p className="max-w-[86ch] [text-wrap:pretty]">{t("usage.prices.footnote")}</p>
      </div>
    </>
  );
}

function PriceChip({ agent, onToggle }: { agent: PriceAgent; onToggle: () => void }) {
  const { t, lang } = useT();
  const on = !agent.hidden;
  const color = vendorColor(agentId(agent.agent));
  return (
    <button
      type="button"
      aria-pressed={on}
      onClick={onToggle}
      title={agent.unpriced_tokens > 0 ? t("usage.prices.tokensUnpriced", { tokens: fmtTok(agent.unpriced_tokens, lang) }) : undefined}
      className={`inline-flex items-center gap-1.5 rounded-sm px-[7px] py-[3px] text-fine text-soft-foreground transition-opacity hover:bg-muted ${on ? "" : "opacity-40"}`}
    >
      <span aria-hidden className="h-2 w-2 shrink-0 rounded-full" style={on ? { background: color } : { boxShadow: "inset 0 0 0 1.5px var(--muted-foreground)" }} />
      {agent.label}
      <span className="tnum font-mono text-muted-foreground">
        {agent.tokens === 0 ? "—" : agent.cost_usd !== null ? `≈ ${fmtUsd(agent.cost_usd, lang)}` : t("usage.prices.unpriced")}
      </span>
    </button>
  );
}

function Kpi({ label, figure, detail }: { label: string; figure: ReactNode; detail: string }) {
  return (
    <div className="flex min-w-0 flex-col gap-0.5 pt-2.5 shadow-[inset_0_1px_0_var(--border)]">
      <span className="truncate text-fine text-soft-foreground">{label}</span>
      <span className={`${HERO} mt-0.5 mb-px leading-[1.1] text-foreground`}>{figure}</span>
      <span className="text-fine text-pretty text-muted-foreground">{detail}</span>
    </div>
  );
}

function CmpLine({ children }: { children: ReactNode }) {
  return <div className="mb-2.5 flex flex-wrap items-baseline gap-x-[18px] gap-y-1 text-fine text-muted-foreground">{children}</div>;
}

function CmpValue({ children, quiet = false }: { children: ReactNode; quiet?: boolean }) {
  return <span className={`tnum ml-1 font-mono text-title ${quiet ? "text-muted-foreground" : "text-foreground"}`}>{children}</span>;
}

function Bars({
  view,
  split,
  setSplit,
  compare,
  setCompare,
  setHourly,
}: {
  view: PriceView;
  split: Split;
  setSplit: (s: Split) => void;
  compare: boolean;
  setCompare: (c: boolean) => void;
  setHourly: (h: boolean) => void;
}) {
  const { t, lang } = useT();
  const est = (v: number) => `≈ ${fmtUsd(v, lang)}`;
  const canCompare = view.previous !== null && !view.hourly;
  const showTicks = compare && canCompare;
  const models = view.chart_models;
  const others = view.other_models > 0;
  const agentLabel = (id: string) => view.agents.find((a) => agentId(a.agent) === id)?.label ?? id;

  const parts = (b: PriceBucket): StackPart[] => {
    if (split === "agent") return b.agents.map((a) => ({ key: agentId(a.agent), color: vendorColor(agentId(a.agent)), value: a.cost_usd }));
    if (split === "model")
      return [
        ...models.map((m, j) => ({ key: m.key, color: modelColor(m), value: b.models[j] ?? 0 })),
        ...(others ? [{ key: "__other", color: OTHER_COLOR, value: b.other_models_usd }] : []),
      ];
    return KINDS.map((k) => ({ key: k.field, color: k.color, value: b.split[k.field] }));
  };
  const label = (key: string): string => {
    if (split === "agent") return agentLabel(key);
    if (split === "model") {
      if (key === "__other") return t("usage.prices.otherModels", { count: view.other_models });
      return models.find((m) => m.key === key)?.label || t("usage.prices.notRecorded");
    }
    const kind = KINDS.find((k) => k.field === key);
    return kind ? t(kind.label) : key;
  };

  const tip = (i: number): TipContent => {
    const b = view.buckets[i];
    if (!b) return { title: "", rows: [] };
    const rows: TipRow[] = parts(b)
      .filter((p) => p.value > 0)
      .map((p) => ({ key: p.key, color: p.color, label: label(p.key), value: est(p.value), square: split === "kind" }));
    const notes: [string, string][] = [];
    if (showTicks && b.previous_usd !== null) notes.push([t("usage.prices.tip.sameDay"), est(b.previous_usd)]);
    if (b.cache_savings_usd > 0) notes.push([t("usage.prices.tip.saved"), est(b.cache_savings_usd)]);
    if (b.unpriced_tokens > 0) notes.push([t("usage.prices.tip.unpriced"), t("usage.prices.tip.tokens", { tokens: fmtTok(b.unpriced_tokens, lang) })]);
    return {
      title: bucketLabel(view.step, b.start_ms, lang).long,
      rows,
      total: rows.length > 1 ? [t("usage.prices.tip.estimate"), est(b.cost_usd)] : null,
      notes,
      empty: t("usage.prices.tip.nothing"),
    };
  };

  const current = Math.max(
    0,
    view.buckets.findIndex((b) => b.current),
  );
  // 168 hourly columns would turn the dots into a dotted rule; by hour the tip says it.
  const anyUnpriced = !view.hourly && view.buckets.some((b) => b.unpriced_tokens > 0);
  const legend: { key: string; color: string; label: string; square?: boolean }[] =
    split === "agent"
      ? view.agents.filter((a) => !a.hidden && (a.cost_usd ?? 0) > 0).map((a) => ({ key: agentId(a.agent), color: vendorColor(agentId(a.agent)), label: a.label }))
      : split === "model"
        ? [
            ...models.map((m) => ({ key: m.key, color: modelColor(m), label: m.label || t("usage.prices.notRecorded") })),
            ...(others ? [{ key: "__other", color: OTHER_COLOR, label: t("usage.prices.otherModels", { count: view.other_models }) }] : []),
          ]
        : KINDS.map((k) => ({ key: k.field, color: k.color, label: t(k.label), square: true }));

  return (
    <Section
      title={view.hourly ? t("usage.prices.bars.hour") : t("usage.prices.bars.day")}
      sub={
        <Segmented<Split>
          value={split}
          onChange={setSplit}
          label={t("usage.prices.split.label")}
          size="sm"
          options={[
            { value: "agent", label: t("usage.prices.split.agent") },
            { value: "model", label: t("usage.prices.split.model") },
            { value: "kind", label: t("usage.prices.split.kind") },
          ]}
        />
      }
      trailing={
        <>
          {view.range === "7d" && (
            <Segmented<"day" | "hour">
              value={view.hourly ? "hour" : "day"}
              onChange={(v) => setHourly(v === "hour")}
              label={t("usage.prices.grain.label")}
              size="sm"
              options={[
                { value: "day", label: t("usage.prices.grain.day") },
                { value: "hour", label: t("usage.prices.grain.hour") },
              ]}
            />
          )}
          <QuietButton
            pressed={showTicks}
            disabled={!canCompare}
            onClick={() => setCompare(!compare)}
            title={canCompare ? t("usage.prices.compareTitle") : view.hourly ? t("usage.prices.compareHourly") : t("usage.prices.compareNone")}
          >
            {t("usage.prices.compare")}
          </QuietButton>
        </>
      }
    >
      <StackedColumns
        stacks={view.buckets.map(parts)}
        ticks={showTicks ? view.buckets.map((b) => b.previous_usd) : null}
        marks={anyUnpriced ? view.buckets.map((b) => b.unpriced_tokens > 0) : null}
        current={current}
        height={190}
        axisLabel={(v) => fmtUsdAxis(v, lang)}
        labels={view.buckets.map((b) => bucketLabel("day", b.start_ms, lang).short)}
        emptyText={t("usage.prices.bars.empty")}
        aria={view.hourly ? t("usage.prices.bars.ariaHour") : t("usage.prices.bars.ariaDay")}
        tip={tip}
      />
      <div className="mt-3 flex flex-wrap gap-x-4 gap-y-1 text-fine text-soft-foreground">
        {legend.map((l) => (
          <span key={l.key} className="inline-flex items-center gap-1.5 whitespace-nowrap">
            <span aria-hidden className={`h-2 w-2 shrink-0 ${l.square ? "rounded-[2px]" : "rounded-full"}`} style={{ background: l.color }} />
            {l.label}
          </span>
        ))}
        {showTicks && (
          <span className="inline-flex items-center gap-1.5 whitespace-nowrap">
            <span aria-hidden className="inline-block w-2.5 border-t-[1.5px] border-foreground opacity-55" />
            {t("usage.prices.legend.tick")}
          </span>
        )}
        {anyUnpriced && (
          <span className="inline-flex items-center gap-1.5 whitespace-nowrap text-muted-foreground">
            <span aria-hidden className="inline-block h-[5px] w-[5px] rounded-full shadow-[inset_0_0_0_1px_var(--muted-foreground)]" />
            {t("usage.prices.legend.unpriced")}
          </span>
        )}
      </div>
    </Section>
  );
}

function Running({ view }: { view: PriceView }) {
  const { t, lang } = useT();
  const est = (v: number) => `≈ ${fmtUsd(v, lang)}`;
  const n = view.buckets.length;
  const prev = view.previous;
  const before = prev ? prev.buckets.slice(0, n).map((b) => b.cumulative_usd) : null;
  const now = view.buckets.map((b) => b.cumulative_usd);
  return (
    <>
      <CmpLine>
        <span>
          <span aria-hidden className="mr-1.5 inline-block w-4 border-t-2 border-foreground align-middle" />
          {t("usage.prices.running.now")} <CmpValue>{est(view.total_usd)}</CmpValue>
        </span>
        {prev ? (
          <span>
            <span aria-hidden className="mr-1.5 inline-block w-4 border-t-[1.5px] border-dashed border-muted-foreground align-middle" />
            {t("usage.prices.running.before", { days: view.days })} <CmpValue quiet>{est(prev.total_usd)}</CmpValue>
          </span>
        ) : (
          <span>{t("usage.prices.running.none")}</span>
        )}
      </CmpLine>
      <Curves
        series={[
          { key: "now", label: t("usage.prices.running.now"), values: now, color: "var(--foreground)", width: 2, area: true },
          ...(before ? [{ key: "before", label: t("usage.prices.running.before", { days: view.days }), values: before, color: "var(--muted-foreground)", width: 1.5, dash: "4 4" }] : []),
        ]}
        height={150}
        axisLabel={(v) => fmtUsdAxis(v, lang)}
        valueLabel={est}
        labels={view.buckets.map((b) => bucketLabel("day", b.start_ms, lang).short)}
        titles={view.buckets.map((b) => bucketLabel(view.step, b.start_ms, lang).long)}
        emptyText={t("usage.prices.bars.empty")}
        aria={t("usage.prices.running.aria")}
        notes={(i) => {
          const a = now[i] ?? 0;
          const b = before?.[i] ?? 0;
          return b > 0 ? [[t("usage.prices.running.difference"), fmtChange((a - b) / b, lang)]] : [];
        }}
      />
    </>
  );
}

/** Columns of the by-agent rows: name, strip, period, vs before, cache saved (the last two from @2xl). */
const MULT_COLS = "grid grid-cols-[110px_minmax(0,1fr)_84px] items-center gap-[18px] @2xl:grid-cols-[150px_minmax(0,1fr)_96px_78px_86px]";

function Multiples({ view, solo, onSolo }: { view: PriceView; solo: string | null; onSolo: (id: string) => void }) {
  const { t } = useT();
  const rows = view.agents.filter((a) => a.tokens > 0);
  if (rows.length === 0) return <p className="text-meta text-muted-foreground">{t("usage.prices.agents.none")}</p>;
  return (
    <div className="flex flex-col">
      <div className={`${MULT_COLS} pb-1.5 text-fine text-muted-foreground`}>
        <span>{t("usage.prices.agents.agent")}</span>
        <span className="truncate">{view.hourly ? t("usage.prices.agents.stripHour") : t("usage.prices.agents.stripDay")}</span>
        <span className="text-right">{t("usage.prices.agents.period")}</span>
        <span className="hidden text-right @2xl:block">{t("usage.prices.agents.before")}</span>
        <span className="hidden text-right @2xl:block">{t("usage.prices.agents.saved")}</span>
      </div>
      {rows.map((a) => (
        <AgentRow key={agentId(a.agent)} view={view} agent={a} solo={solo === agentId(a.agent)} onSolo={() => onSolo(agentId(a.agent))} />
      ))}
    </div>
  );
}

function AgentRow({ view, agent, solo, onSolo }: { view: PriceView; agent: PriceAgent; solo: boolean; onSolo: () => void }) {
  const { t, lang } = useT();
  const est = (v: number) => `≈ ${fmtUsd(v, lang)}`;
  const plot = useRef<HTMLSpanElement>(null);
  const [marked, setMarked] = useState<number | null>(null);
  const [pointer, setPointer] = useState<{ x: number; y: number } | null>(null);
  const id = agentId(agent.agent);
  const color = vendorColor(id);
  const b = marked === null ? undefined : view.buckets[marked];
  const value = marked === null ? 0 : (agent.series[marked] ?? 0);
  const saved = marked === null ? 0 : (agent.savings_series[marked] ?? 0);
  return (
    <button
      type="button"
      aria-pressed={solo}
      title={solo ? t("usage.prices.agents.all") : t("usage.prices.agents.only", { agent: agent.label })}
      onClick={onSolo}
      className={`${MULT_COLS} -mx-1.5 rounded-[6px] px-1.5 py-2.5 text-left shadow-[inset_0_1px_0_var(--border)] transition-[background,opacity] duration-150 ${
        solo ? "bg-[color-mix(in_oklab,var(--primary)_10%,transparent)]" : "hover:bg-muted"
      } ${agent.hidden ? "opacity-40" : ""}`}
    >
      <span className="flex min-w-0 items-center gap-[7px] text-ui text-foreground">
        <span aria-hidden className="h-2 w-2 shrink-0 rounded-full" style={{ background: color }} />
        <span className="truncate">{agent.label}</span>
      </span>
      <span
        ref={plot}
        className="relative block"
        onPointerMove={(e) => {
          const r = plot.current?.getBoundingClientRect();
          if (r) setPointer({ x: e.clientX - r.left, y: e.clientY - r.top });
        }}
        onPointerLeave={() => setPointer(null)}
      >
        <BarStrip values={agent.series} color={color} height={30} marked={marked} onMark={setMarked} />
        {b && pointer && (
          <ChartTip
            plot={plot}
            x={pointer.x}
            y={pointer.y}
            title={`${bucketLabel(view.step, b.start_ms, lang).long} · ${agent.label}`}
            rows={[{ key: "estimate", color, label: t("usage.prices.tip.estimate"), value: value > 0 ? est(value) : "—" }]}
            notes={saved > 0 ? [[t("usage.prices.tip.saved"), est(saved)]] : undefined}
          />
        )}
      </span>
      <span className="tnum text-right font-mono text-ui whitespace-nowrap text-foreground">{agent.cost_usd !== null ? <Est usd={agent.cost_usd} /> : <Unpriced />}</span>
      <span className="tnum hidden text-right font-mono text-fine whitespace-nowrap text-soft-foreground @2xl:block">
        {agent.change !== null ? fmtChange(agent.change, lang) : "—"}
      </span>
      <span className="tnum hidden text-right font-mono text-fine whitespace-nowrap text-muted-foreground @2xl:block">
        {agent.cache_savings_usd > 0 ? est(agent.cache_savings_usd) : "—"}
      </span>
    </button>
  );
}

function UnpricedBlock({ view }: { view: PriceView }) {
  const { t, lang } = useT();
  if (view.unpriced.length === 0) return <p className="text-meta text-muted-foreground">{t("usage.prices.unpricedBlock.none")}</p>;
  return (
    <div className="grid grid-cols-1 gap-x-10 gap-y-2.5 @2xl:grid-cols-[minmax(0,260px)_minmax(0,1fr)]">
      <div>
        <div className="tnum font-mono text-hero leading-[1.1] tracking-[-0.045em] text-soft-foreground">{fmtTok(view.unpriced_tokens, lang)}</div>
        <p className="mt-1 max-w-[46ch] text-fine text-muted-foreground [text-wrap:pretty]">
          {t("usage.prices.unpricedBlock.body", { share: fmtPct(view.unpriced_share, lang) })}
        </p>
      </div>
      <div className="flex flex-col">
        {view.unpriced.map((m, i) => (
          <div
            key={m.key}
            className={`grid grid-cols-[minmax(0,1fr)_auto_70px] items-baseline gap-3 border-b border-border pb-[7px] text-ui ${i === 0 ? "" : "pt-[7px]"}`}
          >
            <span className={`flex min-w-0 items-center gap-1.5 ${m.model ? "text-foreground" : "text-muted-foreground"}`}>
              {m.agents.map((a) => (
                <span
                  key={agentId(a)}
                  aria-hidden
                  className="h-2 w-2 shrink-0 self-center rounded-full"
                  style={{ background: vendorColor(agentId(a)) }}
                  title={view.agents.find((x) => agentId(x.agent) === agentId(a))?.label}
                />
              ))}
              <span className="truncate" title={m.model || undefined}>
                {m.model || t("usage.prices.notRecorded")}
              </span>
            </span>
            <span className="whitespace-nowrap text-fine text-muted-foreground">{t(REASONS[m.reason])}</span>
            <span className="tnum text-right font-mono text-soft-foreground">{fmtTok(m.tokens, lang)}</span>
          </div>
        ))}
      </div>
    </div>
  );
}

/** While prices are off: what they are, and the way to the consent sheet. */
function OffPage({ onTurnOn }: { onTurnOn: () => void }) {
  const { t } = useT();
  return (
    <div className="mt-[26px] max-w-[520px] pt-3 shadow-[inset_0_1px_0_var(--muted-foreground)]">
      <p className="text-ui font-semibold text-foreground">{t("usage.prices.off.label")}</p>
      <div className={`${HERO} mt-3.5 mb-3 leading-none text-muted-foreground`}>
        <span className="mr-[0.18em] align-[0.28em] text-figure">≈</span>$ —
      </div>
      <p className="max-w-[56ch] text-body leading-[1.55] text-soft-foreground [text-wrap:pretty]">{t("usage.prices.off.body")}</p>
      <div className="mt-[18px] flex flex-wrap items-center gap-3">
        <Button variant="accent" onClick={onTurnOn}>
          {t("usage.prices.off.turnOn")}
        </Button>
        <span className="text-fine text-muted-foreground">{t("usage.prices.off.settings")}</span>
      </div>
    </div>
  );
}
