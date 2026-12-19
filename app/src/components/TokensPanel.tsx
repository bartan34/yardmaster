import { useState } from "react";
import { usePopoverReport } from "../hooks/usePopoverUsage";
import { useT } from "../i18n";
import { openDashboard } from "../lib/ipc";
import type { UsageShare } from "../types";
import { EmptyState } from "./EmptyState";
import { Icon } from "./icons";
import {
  Chart,
  CompactShareRow,
  agentOptions,
  periodOptions,
  usageRequest,
  type AgentChoice,
  type Period,
} from "./TokensReport";
import { Button, Card, Segmented, Select, Skeleton, SkeletonRows } from "./ui";

/** Rows shown before "Show all". */
const TOP = 5;

type Dist = "agents" | "projects" | "models" | "providers" | "sessions";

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
  const { usage, error, stale } = usePopoverReport(usageRequest(period, agent));

  const controls = (
    <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5 px-0.5">
      <Segmented size="sm" label={t("usage.tokens.period")} value={period} options={periodOptions()} onChange={setPeriod} />
      <Select size="sm" label={t("usage.tokens.agent")} value={agent} options={agentOptions()} onChange={setAgent} />
    </div>
  );

  if (error && !usage) return <EmptyState title={t("usage.panel.unavailable")} hint={error} />;
  if (!usage) {
    return (
      <div className="flex flex-col gap-2 px-0.5 pt-0.5 pb-1">
        {controls}
        <Card flat padding="none" className="flex flex-col gap-3 p-3">
          <Skeleton className="h-6 w-28" />
          <Skeleton className="h-16 w-full" />
        </Card>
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
    <div className="flex flex-col gap-2 px-0.5 pt-0.5 pb-1">
      {controls}
      {error && <p className="rounded-sm bg-destructive/10 px-2.5 py-1.5 text-meta text-destructive-ink">{error}</p>}
      <div className={`flex flex-col gap-2 transition-opacity duration-[var(--dur)] ${stale ? "opacity-60" : ""}`}>
        <Card flat padding="none" className="flex flex-col gap-3 p-3">
          <div className="flex flex-wrap items-baseline gap-x-2 gap-y-0.5">
            <span className="numeral tnum text-figure leading-none text-foreground">{usage.total}</span>
            <span className="text-meta text-soft-foreground">{usage.summary}</span>
          </div>
          {usage.split.length > 0 && (
            <dl className="grid grid-cols-[repeat(auto-fit,minmax(64px,1fr))] gap-x-3 gap-y-1">
              {usage.split.map((x) => (
                <div key={x.label} title={x.title} className="min-w-0">
                  <dt className="truncate text-fine text-muted-foreground">{x.label}</dt>
                  <dd className="tnum truncate font-mono text-meta text-foreground">{x.value}</dd>
                </div>
              ))}
            </dl>
          )}
          {usage.agents.length > 0 && showChart && (
            <div className="-mx-2.5 flex flex-col gap-1">
              <Chart
                usage={usage}
                split={usage.chart_agents.length > 1 ? split : "kind"}
                onSplit={setSplit}
                height={88}
                compact
              />
            </div>
          )}
        </Card>
        {usage.untracked.map((line) => (
          <p key={line} className="px-1.5 text-fine leading-snug text-muted-foreground [text-wrap:pretty]">
            {line}
          </p>
        ))}
        {usage.agents.length === 0 ? (
          <EmptyState title={t("usage.tokens.emptyTitle")} hint={t("usage.tokens.emptyHint")} />
        ) : (
          <section aria-label={t("usage.panel.distribution")} className="flex flex-col gap-1">
            <div className="px-1">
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
          </section>
        )}
      </div>
      <div className="flex items-center justify-between gap-2 pl-1">
        {current && current.rows.length > TOP && usage.agents.length > 0 ? (
          <button
            type="button"
            onClick={() => setAll((a) => !a)}
            className="rounded-sm px-1.5 py-0.5 text-meta text-primary-ink transition-colors hover:bg-accent"
          >
            {all ? t("usage.panel.showFewer") : t("usage.panel.showAll", { count: current.rows.length })}
          </button>
        ) : (
          <span />
        )}
        <Button size="xs" icon={<Icon.External />} onClick={() => void openDashboard("usage")}>
          {t("usage.panel.openUsage")}
        </Button>
      </div>
    </div>
  );
}
