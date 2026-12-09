import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { getUsage, listSessions, openDashboard } from "../lib/ipc";
import type { UsagePayload, UsageShare } from "../types";
import { EmptyState } from "./EmptyState";
import {
  Chart,
  CompactShareRow,
  Totals,
  agentOptions,
  periodOptions,
  usageRequest,
  type AgentChoice,
  type Period,
} from "./TokensReport";
import { Segmented, SkeletonRows } from "./ui";

/** Refresh at most this often while the tab is open. */
const REFRESH_MS = 60_000;
/** A fresh scan when the popover is opened again after this long. */
const RESCAN_MS = 60_000;
/** Rows shown before "Show all". */
const TOP = 5;

type Dist = "agents" | "projects" | "models" | "providers" | "sessions";

/**
 * The usage for a period and agent, reloaded every minute while mounted.
 * `get_usage` counts the sessions of the last scan, which only the dashboard used to
 * make, so this scans when it mounts and again when the popover is opened (its window
 * takes focus) after a minute or more; the minute ticks reuse that scan (it reads every
 * transcript, so it is not polled while the popover is hidden). A changed period or
 * agent keeps the previous payload (`stale`) until the new one arrives.
 */
function useUsage(period: Period, agent: AgentChoice): { usage: UsagePayload | null; error: string | null; stale: boolean } {
  const [loaded, setLoaded] = useState<{ key: string; usage: UsagePayload } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const scannedAt = useRef(0);
  const key = `${period}/${agent}`;
  useEffect(() => {
    let alive = true;
    const load = (scan: boolean) =>
      (scan
        ? listSessions().then(() => {
            scannedAt.current = Date.now();
          })
        : Promise.resolve()
      )
        .then(() => getUsage(usageRequest(period, agent)))
        .then((u) => {
          if (alive) {
            setLoaded({ key, usage: u });
            setError(null);
          }
        })
        .catch((e: unknown) => {
          if (alive) setError(String(e));
        });
    const onFocus = () => void load(Date.now() - scannedAt.current >= RESCAN_MS);
    void load(Date.now() - scannedAt.current >= RESCAN_MS);
    const t = setInterval(() => void load(false), REFRESH_MS);
    window.addEventListener("focus", onFocus);
    return () => {
      alive = false;
      clearInterval(t);
      window.removeEventListener("focus", onFocus);
    };
  }, [period, agent, key]);
  return { usage: loaded?.usage ?? null, error, stale: loaded !== null && loaded.key !== key };
}

/**
 * The popover's Tokens tab: a compact Usage report (period and agent, total and split,
 * per-day bars, and the agent / project / model / session lists). Tokens only. All numbers
 * and labels come from Rust; this picks, slices, and lays them out.
 */
export function TokensPanel() {
  const { t } = useT();
  const [period, setPeriod] = useState<Period>("1");
  const [agent, setAgent] = useState<AgentChoice>("all");
  const [split, setSplit] = useState<"agent" | "kind">("agent");
  const [dist, setDist] = useState<Dist>("agents");
  const [all, setAll] = useState(false);
  const { usage, error, stale } = useUsage(period, agent);

  const controls = (
    <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5 px-2.5 pt-1 pb-1">
      <Segmented size="sm" label={t("usage.tokens.period")} value={period} options={periodOptions()} onChange={setPeriod} />
      <Segmented size="sm" label={t("usage.tokens.agent")} value={agent} options={agentOptions()} onChange={setAgent} />
    </div>
  );

  if (error && !usage) return <EmptyState title={t("usage.panel.unavailable")} hint={error} />;
  if (!usage) {
    return (
      <div className="flex flex-col gap-1">
        {controls}
        <SkeletonRows count={3} />
      </div>
    );
  }

  const tabs: { value: Dist; label: string; rows: UsageShare[] }[] = [
    { value: "agents", label: t("usage.panel.agents"), rows: usage.agents },
    { value: "projects", label: t("usage.tokens.projects"), rows: usage.projects },
    { value: "models", label: t("usage.tokens.models"), rows: usage.models },
    ...(usage.providers.length > 0 ? [{ value: "providers" as const, label: t("usage.tokens.providers"), rows: usage.providers }] : []),
    { value: "sessions", label: t("usage.panel.sessions"), rows: usage.sessions },
  ];
  const current = tabs.find((t) => t.value === dist) ?? tabs[0];
  const rows = current ? (all ? current.rows : current.rows.slice(0, TOP)) : [];
  // Today is one bar: the lists carry the same picture, so the chart waits for a longer period.
  const showChart = usage.bars.length > 1;

  return (
    <div className="flex flex-col gap-1">
      {controls}
      {error && <p className="mx-2.5 rounded-control bg-danger/10 px-2.5 py-1.5 text-meta text-danger">{error}</p>}
      <div className={`flex flex-col gap-1 transition-opacity duration-150 ${stale ? "opacity-60" : ""}`}>
        <Totals usage={usage} compact />
        {usage.agents.length === 0 ? (
          <EmptyState
            title={t("usage.tokens.emptyTitle")}
            hint={t("usage.tokens.emptyHint")}
          />
        ) : (
          <>
            {showChart && (
              <Chart
                usage={usage}
                split={usage.chart_agents.length > 1 ? split : "kind"}
                onSplit={setSplit}
                height={88}
                compact
              />
            )}
            <section aria-label={t("usage.panel.distribution")} className="pt-1">
              <div className="px-2.5 pb-1">
                <Segmented
                  variant="tabs"
                  size="sm"
                  label={t("usage.panel.show")}
                  value={current?.value ?? "agents"}
                  options={tabs.map(({ value, label }) => ({ value, label }))}
                  onChange={(v) => {
                    setDist(v);
                    setAll(false);
                  }}
                />
              </div>
              <ul className="flex flex-col gap-px">
                {rows.map((r) => (
                  <CompactShareRow key={r.key} row={r} />
                ))}
              </ul>
              {current && current.rows.length > TOP && (
                <button
                  type="button"
                  onClick={() => setAll((a) => !a)}
                  className="mt-0.5 rounded-row px-2.5 py-1 text-meta text-ink-3 hover:text-ink"
                >
                  {all ? t("usage.panel.showFewer") : t("usage.panel.showAll", { count: current.rows.length })}
                </button>
              )}
            </section>
          </>
        )}
      </div>
      <div className="px-2.5 py-1">
        <button
          type="button"
          onClick={() => void openDashboard("usage")}
          className="rounded-row text-meta text-ink-2 hover:text-ink"
        >
          {t("usage.panel.openUsage")}
        </button>
      </div>
    </div>
  );
}
