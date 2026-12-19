import { useEffect, useState } from "react";
import { Icon } from "../components/icons";
import { PricesConsent, usePriceStatus } from "../components/PricesSheet";
import { AgentCard } from "../components/UsageAgents";
import { UsageBreakdown } from "../components/UsageBreakdown";
import { HeatRamp, UsageHeat, UsageProjects } from "../components/UsageHeat";
import { UsageHero } from "../components/UsageHero";
import { UsageLimits } from "../components/UsageLimits";
import { Section } from "../components/UsageSection";
import { Button, IconButton, Notice, Segmented, SkeletonRows } from "../components/ui";
import type { SessionsState } from "../hooks/useSessions";
import { useT, type TKey } from "../i18n";
import { getUsagePage, rescan } from "../lib/ipc";
import {
  agentId,
  KNOWN_AGENTS,
  type AppSettings,
  type KnownAgentId,
  type PriceRange,
  type UsageCount,
  type UsageLimits as Limits,
  type UsagePage,
  type UsageRange,
} from "../types";
import { UsagePrices } from "./UsagePrices";
import { ViewHeader } from "./ViewHeader";
import { Footnotes } from "./ReclaimAgents";

const RANGES: readonly { value: UsageRange; label: TKey; title: TKey }[] = [
  { value: "24h", label: "usage.page.range.24h", title: "usage.page.range.24hTitle" },
  { value: "7d", label: "usage.page.range.7d", title: "usage.page.range.7dTitle" },
  { value: "30d", label: "usage.page.range.30d", title: "usage.page.range.30dTitle" },
  { value: "90d", label: "usage.page.range.90d", title: "usage.page.range.90dTitle" },
  { value: "all", label: "usage.page.range.all", title: "usage.page.range.allTitle" },
];

const isKnown = (id: string): id is KnownAgentId => KNOWN_AGENTS.some((a) => a.value === id);

/** Where the Prices page opens for a Usage range: 24 h as 7 days by hour, all time as 90 days. */
function pricesFor(range: UsageRange): { range: PriceRange; hourly: boolean } {
  if (range === "24h") return { range: "7d", hourly: true };
  if (range === "all") return { range: "90d", hourly: false };
  return { range, hourly: false };
}

/**
 * Usage (Studio, "overview card + rail"): what the agents used over a period, counted
 * the way the Count preset says. One overview card (counted tokens, change, the chart per
 * bucket or running total, agent chips, four stats); under it the agent cards with their
 * closest plan limit, the weekday × hour heatmap, and top projects, beside a Limits rail
 * (the user's order, hiding, rings / bars / numbers, sign-in guides) that drops under
 * the main column in a narrow window; then the sortable breakdown. Every number comes
 * from Rust (`usage_page.rs`, command `get_usage_page`) for the sessions of the window's
 * one scan, so a rescan refreshes it. Prices are opt-in estimates on their own page
 * (`UsagePrices`), opened from the Prices button; while they are off the button asks
 * first. This page never prices anything.
 */
export function UsageView({
  sessions,
  settings,
  limits,
}: {
  sessions: SessionsState;
  settings: AppSettings;
  /** Live limits from `ports.limits` (`limits://snapshot`); falls back to `page.limits`. */
  limits: Limits[] | null;
}) {
  const { t } = useT();
  const { data, loading, error, refresh } = sessions;
  const [range, setRange] = useState<UsageRange>("7d");
  const [count, setCount] = useState<UsageCount>("all");
  const [hidden, setHidden] = useState<KnownAgentId[]>([]);
  const [page, setPage] = useState<UsagePage | null>(null);
  /** The request `page` answers; while it differs from the controls, a new one is loading. */
  const [shownFor, setShownFor] = useState("");
  const wanted = `${range}:${count}:${hidden.join(",")}`;
  const [pageError, setPageError] = useState<string | null>(null);
  const [retryTick, setRetryTick] = useState(0);
  /** The Prices page, open in place of the Usage content, and where it started. */
  const [prices, setPrices] = useState<{ range: PriceRange; hourly: boolean } | null>(null);
  const [consent, setConsent] = useState(false);
  const [priceStatus] = usePriceStatus();
  // Rust orders the limits and words them (used or left, reset style, pace); when any
  // of those settings change, ask again so a move or hide shows at once.
  const arrangement = [
    settings.limits_order.join(","),
    settings.limits_hidden.join(","),
    settings.limits_windows_order.join(","),
    settings.limits_windows_hidden.join(","),
    settings.limits_show,
    settings.reset_style,
    String(settings.show_pace),
  ].join("|");

  useEffect(() => {
    if (!data) return;
    let cancelled = false;
    const asked = `${range}:${count}:${hidden.join(",")}`;
    setPageError(null);
    getUsagePage({ range, count, hidden })
      .then((p) => {
        if (cancelled) return;
        setPage(p);
        setShownFor(asked);
        setPageError(null);
      })
      .catch((err: unknown) => {
        if (!cancelled) setPageError(String(err));
      });
    return () => {
      cancelled = true;
    };
  }, [data, range, count, hidden, arrangement, retryTick]);

  const loadError = error ?? pageError;
  const scanAgain = () => {
    // Live limits come from the poller, independently of the session scan.
    void rescan().catch((err: unknown) => setPageError(String(err)));
    refresh();
  };
  const retry = () => {
    if (!data) refresh();
    else setRetryTick((n) => n + 1);
  };

  const ids = page ? page.agents.map((c) => agentId(c.agent)).filter(isKnown) : [];
  const shownIds = ids.filter((id) => !hidden.includes(id));
  /** The one agent shown when every other card is hidden, if that is the state. */
  const solo = ids.length > 1 && shownIds.length === 1 ? (shownIds[0] ?? null) : null;
  const toggle = (id: string) => {
    if (!isKnown(id)) return;
    setHidden((h) => (h.includes(id) ? h.filter((x) => x !== id) : [...h, id]));
  };
  const soloOn = (id: string) => {
    if (!isKnown(id)) return;
    setHidden(solo === id ? [] : ids.filter((x) => x !== id));
  };
  const liveLimits = limits ?? page?.limits ?? [];
  const openPrices = () => {
    if (priceStatus && !priceStatus.enabled) setConsent(true);
    else setPrices(pricesFor(range));
  };

  if (prices) return <UsagePrices initial={prices} hidden={hidden} setHidden={setHidden} onBack={() => setPrices(null)} />;

  return (
    <div className="flex h-full flex-col">
      <ViewHeader title={t("usage.view.title")} subtitle={t("usage.view.subtitle")}>
        <Segmented<UsageRange>
          value={range}
          onChange={setRange}
          label={t("usage.page.range.label")}
          size="sm"
          options={RANGES.map((r) => ({ value: r.value, label: t(r.label), title: t(r.title) }))}
        />
        <Button size="sm" variant="secondary" title={t("usage.prices.buttonTitle")} onClick={openPrices}>
          {t("usage.prices.button")}
        </Button>
        <IconButton label={t("usage.view.scanAgain")} onClick={scanAgain} busy={loading} size="md">
          <Icon.Refresh />
        </IconButton>
      </ViewHeader>

      <main className="scroll @container flex-1 overflow-y-auto px-[var(--view-pad)] pt-1 pb-6">
        {loadError && (
          <Notice
            tone="destructive"
            className="mb-3"
            action={
              (!data || !page) && (
                <Button size="sm" variant="secondary" onClick={retry}>
                  {t("common.retry")}
                </Button>
              )
            }
          >
            {loadError}
          </Notice>
        )}
        {!data || !page ? (
          loadError ? null : <SkeletonRows count={5} />
        ) : (
          <div className={`flex flex-col gap-4 transition-opacity duration-150 ${shownFor === wanted ? "" : "opacity-60"}`} aria-busy={shownFor !== wanted}>
            <UsageHero page={page} range={range} count={count} setCount={setCount} onToggle={toggle} />

            <div className={`grid grid-cols-1 items-start gap-4 ${liveLimits.length > 0 ? "@[760px]:grid-cols-[minmax(0,1fr)_300px]" : ""}`}>
              <div className="flex min-w-0 flex-col gap-4">
                <section aria-label={t("usage.page.agents.title")} className="min-w-0">
                  <div className="mb-2.5 flex flex-wrap items-baseline gap-x-3 gap-y-1 px-1">
                    <h2 className="text-title font-strong tracking-[-0.01em] text-foreground">{t("usage.page.agents.title")}</h2>
                    <span className="text-fine text-muted-foreground">{solo ? t("usage.page.agents.solo") : t("usage.page.agents.hint")}</span>
                  </div>
                  {page.agents.length === 0 ? (
                    <p className="card-flat p-4 text-meta text-muted-foreground">{t("usage.page.agents.none")}</p>
                  ) : (
                    <div className="grid grid-cols-1 gap-3 @[520px]:grid-cols-2">
                      {page.agents.map((c) => (
                        <AgentCard
                          key={agentId(c.agent)}
                          card={c}
                          page={page}
                          limits={liveLimits}
                          solo={solo === agentId(c.agent)}
                          onSolo={() => soloOn(agentId(c.agent))}
                        />
                      ))}
                    </div>
                  )}
                </section>

                <Section title={t("usage.page.heat.title")} sub={t("usage.page.heat.sub")} trailing={<HeatRamp />}>
                  <UsageHeat page={page} />
                </Section>
                <Section title={t("usage.page.projects.title")} sub={t("usage.page.projects.sub")}>
                  <UsageProjects page={page} />
                </Section>
              </div>

              {liveLimits.length > 0 && (
                <aside className="min-w-0">
                  <UsageLimits limits={liveLimits} settings={settings} />
                </aside>
              )}
            </div>

            <Section title={t("usage.page.table.title")}>
              <UsageBreakdown page={page} />
            </Section>

            {page.untracked.length > 0 && (
              <div className="flex flex-col gap-0.5 px-1">
                {page.untracked.map((line) => (
                  <p key={line} className="text-fine text-muted-foreground [text-wrap:pretty]">
                    {line}
                  </p>
                ))}
              </div>
            )}

            <Footnotes durationMs={data.duration_ms} lead={t("usage.view.footnote")} notes={data.notes} />
          </div>
        )}
      </main>
      {consent && (
        <PricesConsent
          onClose={() => setConsent(false)}
          onEnabled={() => {
            setConsent(false);
            setPrices(pricesFor(range));
          }}
        />
      )}
    </div>
  );
}
